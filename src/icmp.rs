use std::io;
use std::mem::MaybeUninit;
use std::net::{IpAddr, SocketAddr, SocketAddrV4, SocketAddrV6};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use socket2::{Domain, Protocol, Socket, Type};

use crate::engine::{Reply, Transport};

const ECHO_REQUEST_V4: u8 = 8;
const ECHO_REPLY_V4: u8 = 0;
const ECHO_REQUEST_V6: u8 = 128;
const ECHO_REPLY_V6: u8 = 129;
const HEADER_LEN: usize = 8;

/// Internet checksum (RFC 1071).
pub fn checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    let mut chunks = data.chunks_exact(2);
    for c in &mut chunks {
        sum += u16::from_be_bytes([c[0], c[1]]) as u32;
    }
    if let [last] = chunks.remainder() {
        sum += (*last as u32) << 8;
    }
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// Builds an echo request. The ICMPv6 checksum is left to the kernel.
pub fn echo_request(v6: bool, ident: u16, seq: u16, payload_len: usize) -> Vec<u8> {
    let mut pkt = vec![0u8; HEADER_LEN + payload_len];
    pkt[0] = if v6 { ECHO_REQUEST_V6 } else { ECHO_REQUEST_V4 };
    pkt[4..6].copy_from_slice(&ident.to_be_bytes());
    pkt[6..8].copy_from_slice(&seq.to_be_bytes());
    for (i, b) in pkt[HEADER_LEN..].iter_mut().enumerate() {
        *b = i as u8;
    }
    if !v6 {
        let sum = checksum(&pkt);
        pkt[2..4].copy_from_slice(&sum.to_be_bytes());
    }
    pkt
}

#[derive(Debug, PartialEq, Eq)]
pub struct EchoReply {
    pub ident: u16,
    pub seq: u16,
    /// ICMP message length, header included.
    pub len: usize,
}

/// Parses an echo reply. Raw IPv4 sockets hand us the IP header too.
pub fn parse_echo_reply(buf: &[u8], v6: bool, ip_header: bool) -> Option<EchoReply> {
    let icmp = if ip_header {
        let first = *buf.first()?;
        if first >> 4 != 4 || buf.len() < 20 || buf[9] != 1 {
            return None;
        }
        buf.get(((first & 0x0f) as usize) * 4..)?
    } else {
        buf
    };
    if icmp.len() < HEADER_LEN {
        return None;
    }
    let want = if v6 { ECHO_REPLY_V6 } else { ECHO_REPLY_V4 };
    if icmp[0] != want || icmp[1] != 0 {
        return None;
    }
    Some(EchoReply {
        ident: u16::from_be_bytes([icmp[4], icmp[5]]),
        seq: u16::from_be_bytes([icmp[6], icmp[7]]),
        len: icmp.len(),
    })
}

struct IcmpSocket {
    sock: Socket,
    v6: bool,
    raw: bool,
}

/// ICMP echo over unprivileged datagram sockets, or raw sockets as a fallback.
pub struct IcmpTransport {
    v4: Option<IcmpSocket>,
    v6: Option<IcmpSocket>,
    ident: u16,
    payload_len: usize,
    buf: Vec<MaybeUninit<u8>>,
    pub notes: Vec<String>,
}

fn ping_group_range() -> String {
    std::fs::read_to_string("/proc/sys/net/ipv4/ping_group_range")
        .map(|s| s.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_else(|_| "unknown".into())
}

fn privilege_hint() -> String {
    format!(
        "unprivileged ICMP needs your group id inside net.ipv4.ping_group_range (now \"{}\"), \
         raw sockets need CAP_NET_RAW. Try: sudo sysctl -w net.ipv4.ping_group_range=\"0 2147483647\" \
         or: sudo setcap cap_net_raw+ep {}",
        ping_group_range(),
        crate::arp::exe_path()
    )
}

fn open_socket(v6: bool, force_raw: bool, notes: &mut Vec<String>) -> Result<IcmpSocket> {
    let (domain, proto) = if v6 {
        (Domain::IPV6, Protocol::ICMPV6)
    } else {
        (Domain::IPV4, Protocol::ICMPV4)
    };
    let family = if v6 { "IPv6" } else { "IPv4" };
    let mut raw = force_raw;
    let sock = if force_raw {
        Socket::new(domain, Type::RAW, Some(proto))
    } else {
        match Socket::new(domain, Type::DGRAM, Some(proto)) {
            Ok(s) => Ok(s),
            Err(e) if is_denied(&e) => {
                raw = true;
                let s = Socket::new(domain, Type::RAW, Some(proto));
                if s.is_ok() {
                    notes.push(format!(
                        "unprivileged {family} ICMP sockets not allowed by net.ipv4.ping_group_range \
                         (\"{}\"), using a raw socket (CAP_NET_RAW)",
                        ping_group_range()
                    ));
                }
                s
            }
            Err(e) => Err(e),
        }
    };
    let sock = sock.map_err(|e| {
        let kind = if raw { "raw" } else { "datagram" };
        if is_denied(&e) && force_raw {
            anyhow!("cannot open {family} ICMP raw socket: {e}; raw sockets need CAP_NET_RAW")
        } else if is_denied(&e) {
            anyhow!(
                "cannot open {family} ICMP {kind} socket: {e}; {}",
                privilege_hint()
            )
        } else {
            anyhow!("cannot open {family} ICMP {kind} socket: {e}")
        }
    })?;
    sock.set_nonblocking(true)?;
    let _ = sock.set_recv_buffer_size(1 << 20);
    Ok(IcmpSocket { sock, v6, raw })
}

fn is_denied(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(libc::EACCES) | Some(libc::EPERM) | Some(libc::EPROTONOSUPPORT)
    )
}

impl IcmpTransport {
    pub fn open(need_v4: bool, need_v6: bool, force_raw: bool, payload_len: usize) -> Result<Self> {
        let mut notes = Vec::new();
        let v4 = if need_v4 {
            Some(open_socket(false, force_raw, &mut notes)?)
        } else {
            None
        };
        let v6 = if need_v6 {
            Some(open_socket(true, force_raw, &mut notes)?)
        } else {
            None
        };
        Ok(IcmpTransport {
            v4,
            v6,
            ident: (std::process::id() & 0xffff) as u16,
            payload_len,
            buf: vec![MaybeUninit::uninit(); 65536],
            notes,
        })
    }

    fn drain(sock: &IcmpSocket, ident: u16, buf: &mut [MaybeUninit<u8>], out: &mut Vec<Reply>) {
        loop {
            let (n, from) = match sock.sock.recv_from(buf) {
                Ok(r) => r,
                Err(_) => return,
            };
            let at = Instant::now();
            // SAFETY: recv_from initialized the first n bytes.
            let data = unsafe { std::slice::from_raw_parts(buf.as_ptr() as *const u8, n) };
            let Some(from) = from.as_socket() else {
                continue;
            };
            let ip_header = sock.raw && !sock.v6;
            let Some(reply) = parse_echo_reply(data, sock.v6, ip_header) else {
                continue;
            };
            // Datagram sockets get their id from the kernel and only see their own replies.
            if sock.raw && reply.ident != ident {
                continue;
            }
            out.push(Reply {
                from: from.ip(),
                seq: Some(reply.seq),
                bytes: reply.len,
                mac: None,
                at,
            });
        }
    }
}

impl Transport for IcmpTransport {
    fn send(&mut self, addr: IpAddr, scope: u32, seq: u16) -> io::Result<()> {
        let (sock, dest) = match addr {
            IpAddr::V4(a) => (&self.v4, SocketAddr::V4(SocketAddrV4::new(a, 0))),
            IpAddr::V6(a) => (&self.v6, SocketAddr::V6(SocketAddrV6::new(a, 0, 0, scope))),
        };
        let sock = sock
            .as_ref()
            .ok_or_else(|| io::Error::other("no socket for this address family"))?;
        let pkt = echo_request(sock.v6, self.ident, seq, self.payload_len);
        sock.sock.send_to(&pkt, &dest.into()).map(|_| ())
    }

    fn wait(&mut self, timeout: Duration) -> io::Result<Vec<Reply>> {
        let socks: Vec<&IcmpSocket> = self.v4.iter().chain(self.v6.iter()).collect();
        let mut fds: Vec<libc::pollfd> = socks
            .iter()
            .map(|s| libc::pollfd {
                fd: s.sock.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        crate::engine::poll(&mut fds, timeout)?;
        let mut out = Vec::new();
        for (s, fd) in socks.iter().zip(&fds) {
            if fd.revents != 0 {
                Self::drain(s, self.ident, &mut self.buf, &mut out);
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_rfc1071_example() {
        // Example words from RFC 1071 section 3: sum is 0xddf2, checksum its complement.
        let data = [0x00, 0x01, 0xf2, 0x03, 0xf4, 0xf5, 0xf6, 0xf7];
        assert_eq!(checksum(&data), !0xddf2);
    }

    #[test]
    fn checksum_odd_length() {
        assert_eq!(checksum(&[0xff]), !0xff00);
    }

    #[test]
    fn request_v4_has_valid_checksum() {
        let pkt = echo_request(false, 0x1234, 7, 56);
        assert_eq!(pkt.len(), 64);
        assert_eq!(pkt[0], 8);
        assert_eq!(&pkt[4..8], &[0x12, 0x34, 0, 7]);
        assert_eq!(checksum(&pkt), 0);
    }

    #[test]
    fn request_v6() {
        let pkt = echo_request(true, 1, 2, 0);
        assert_eq!(pkt, vec![128, 0, 0, 0, 0, 1, 0, 2]);
    }

    #[test]
    fn parse_reply_without_header() {
        let mut pkt = echo_request(false, 9, 300, 16);
        pkt[0] = 0;
        let r = parse_echo_reply(&pkt, false, false).unwrap();
        assert_eq!(
            r,
            EchoReply {
                ident: 9,
                seq: 300,
                len: 24
            }
        );
        // A request is not a reply.
        assert!(parse_echo_reply(&echo_request(false, 9, 300, 16), false, false).is_none());
        assert!(parse_echo_reply(&pkt[..7], false, false).is_none());
    }

    #[test]
    fn parse_reply_with_ip_header() {
        let mut ip = vec![0u8; 20];
        ip[0] = 0x45;
        ip[9] = 1;
        let mut icmp = echo_request(false, 5, 6, 8);
        icmp[0] = 0;
        ip.extend_from_slice(&icmp);
        let r = parse_echo_reply(&ip, false, true).unwrap();
        assert_eq!((r.ident, r.seq, r.len), (5, 6, 16));
        ip[9] = 6;
        assert!(parse_echo_reply(&ip, false, true).is_none());
    }

    #[test]
    fn parse_reply_v6() {
        let pkt = [129, 0, 0, 0, 0, 1, 0, 2];
        assert_eq!(parse_echo_reply(&pkt, true, false).unwrap().seq, 2);
        let pkt = [128, 0, 0, 0, 0, 1, 0, 2];
        assert!(parse_echo_reply(&pkt, true, false).is_none());
    }
}

#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;

    /// RFC 1071 sum, folded once at the end from a 64-bit total.
    fn reference_checksum(data: &[u8]) -> u16 {
        let mut sum: u64 = 0;
        for (i, b) in data.iter().enumerate() {
            sum += if i % 2 == 0 {
                (*b as u64) << 8
            } else {
                *b as u64
            };
        }
        while sum > 0xffff {
            sum = (sum & 0xffff) + (sum >> 16);
        }
        !(sum as u16)
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn checksum_matches_reference(data in prop::collection::vec(any::<u8>(), 0..3000)) {
            prop_assert_eq!(checksum(&data), reference_checksum(&data));
        }

        /// Storing the checksum in an even-length message makes it sum to zero.
        #[test]
        fn checksum_verifies(mut data in prop::collection::vec(any::<u8>(), 2..1500)) {
            if data.len() % 2 == 1 {
                data.push(0);
            }
            data[0] = 0;
            data[1] = 0;
            let sum = checksum(&data);
            data[..2].copy_from_slice(&sum.to_be_bytes());
            prop_assert_eq!(checksum(&data), 0);
        }

        #[test]
        fn request_reply_round_trip(
            v6 in any::<bool>(),
            ident in any::<u16>(),
            seq in any::<u16>(),
            len in 0usize..2000,
        ) {
            let mut pkt = echo_request(v6, ident, seq, len);
            prop_assert_eq!(pkt.len(), HEADER_LEN + len);
            prop_assert_eq!(pkt[0], if v6 { ECHO_REQUEST_V6 } else { ECHO_REQUEST_V4 });
            if !v6 {
                prop_assert_eq!(checksum(&pkt), 0);
            }
            // A request is never taken for a reply.
            prop_assert!(parse_echo_reply(&pkt, v6, false).is_none());
            pkt[0] = if v6 { ECHO_REPLY_V6 } else { ECHO_REPLY_V4 };
            let want = EchoReply { ident, seq, len: HEADER_LEN + len };
            prop_assert_eq!(parse_echo_reply(&pkt, v6, false), Some(want));
        }

        /// Raw IPv4 sockets put the IP header, with options, in front.
        #[test]
        fn reply_after_ip_header(
            ihl in 5u8..=15,
            ident in any::<u16>(),
            seq in any::<u16>(),
            len in 0usize..200,
        ) {
            let mut buf = vec![0u8; ihl as usize * 4];
            buf[0] = 0x40 | ihl;
            buf[9] = 1;
            let mut icmp = echo_request(false, ident, seq, len);
            icmp[0] = ECHO_REPLY_V4;
            buf.extend_from_slice(&icmp);
            let r = parse_echo_reply(&buf, false, true).unwrap();
            prop_assert_eq!((r.ident, r.seq, r.len), (ident, seq, HEADER_LEN + len));
        }

        /// Whatever arrives on the socket, the parser returns instead of panicking,
        /// and a reply it accepts fits in what was received.
        #[test]
        fn parser_never_panics(
            buf in prop::collection::vec(any::<u8>(), 0..128),
            v6 in any::<bool>(),
            ip_header in any::<bool>(),
        ) {
            if let Some(r) = parse_echo_reply(&buf, v6, ip_header) {
                prop_assert!(r.len >= HEADER_LEN && r.len <= buf.len());
            }
        }
    }
}
