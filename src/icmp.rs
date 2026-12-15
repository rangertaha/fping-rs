use std::io;
use std::mem::MaybeUninit;
use std::net::{IpAddr, SocketAddr, SocketAddrV4, SocketAddrV6};
use std::os::fd::AsRawFd;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use socket2::{Domain, Protocol, Socket, Type};

use crate::engine::{IcmpError, Reply, Transport};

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

/// fping's names for ICMP destination unreachable codes 0 to 15.
const UNREACH_V4: [&str; 16] = [
    "ICMP Network Unreachable",
    "ICMP Host Unreachable",
    "ICMP Protocol Unreachable",
    "ICMP Port Unreachable",
    "ICMP Unreachable (Fragmentation Needed)",
    "ICMP Unreachable (Source Route Failed)",
    "ICMP Unreachable (Destination Network Unknown)",
    "ICMP Unreachable (Destination Host Unknown)",
    "ICMP Unreachable (Source Host Isolated)",
    "ICMP Unreachable (Communication with Network Prohibited)",
    "ICMP Unreachable (Communication with Host Prohibited)",
    "ICMP Unreachable (Network Unreachable For Type Of Service)",
    "ICMP Unreachable (Host Unreachable For Type Of Service)",
    "ICMP Unreachable (Communication Administratively Prohibited)",
    "ICMP Unreachable (Host Precedence Violation)",
    "ICMP Unreachable (Precedence cutoff in effect)",
];

const UNREACH_V6: [&str; 7] = [
    "No Route to Destination",
    "Communication with Destination Administratively Prohibited",
    "Beyond Scope of Source Address",
    "Address Unreachable",
    "Port Unreachable",
    "Source Address Failed Ingress/Egress Policy",
    "Reject Route to Destination",
];

const TIME_EXCEEDED_V6: [&str; 2] = [
    "Hop Limit Exceeded in Transit",
    "Fragment Reassembly Time Exceeded",
];

const PARAM_PROBLEM_V6: [&str; 3] = [
    "Erroneous Header Field",
    "Unrecognized Next Header",
    "Unrecognized IPv6 Option",
];

/// What an ICMP error says, worded as fping prints it, or None for a type
/// that isn't an error about a packet we sent.
pub fn error_message(v6: bool, typ: u8, code: u8) -> Option<String> {
    let named = |what: &str, names: &[&str]| match names.get(code as usize) {
        Some(name) => format!("{what} ({name})"),
        None => format!("{what} (Code {code})"),
    };
    let msg = if v6 {
        match typ {
            1 => named("ICMPv6 Destination Unreachable", &UNREACH_V6),
            2 => "ICMPv6 Packet Too Big".into(),
            3 => named("ICMPv6 Time Exceeded", &TIME_EXCEEDED_V6),
            4 => named("ICMPv6 Parameter Problem", &PARAM_PROBLEM_V6),
            _ => return None,
        }
    } else {
        match typ {
            3 => UNREACH_V4
                .get(code as usize)
                .unwrap_or(&"ICMP Unreachable (Invalid Code)")
                .to_string(),
            4 => "ICMP Source Quench".into(),
            5 => "ICMP Redirect".into(),
            11 => "ICMP Time Exceeded".into(),
            12 => "ICMP Parameter Problem".into(),
            _ => return None,
        }
    };
    Some(msg)
}

/// An ICMP error and the echo request it quotes.
#[derive(Debug, PartialEq, Eq)]
pub struct ErrorReport {
    pub message: String,
    /// Where the echo request was sent.
    pub dest: IpAddr,
    pub ident: u16,
    pub seq: u16,
}

/// Parses an ICMP error that quotes one of our echo requests, as a raw
/// socket receives it: with the IP header for IPv4, without for IPv6.
pub fn parse_icmp_error(buf: &[u8], v6: bool) -> Option<ErrorReport> {
    let icmp = if v6 {
        buf
    } else {
        let first = *buf.first()?;
        if first >> 4 != 4 || buf.len() < 20 || buf[9] != 1 {
            return None;
        }
        buf.get(((first & 0x0f) as usize) * 4..)?
    };
    let message = error_message(v6, *icmp.first()?, *icmp.get(1)?)?;
    // The quoted packet starts after the 8 byte ICMP header.
    let inner = icmp.get(HEADER_LEN..)?;
    let (dest, echo) = if v6 {
        // A fixed IPv6 header with ICMPv6 as the next header.
        if inner.len() < 40 || inner[0] >> 4 != 6 || inner[6] != 58 {
            return None;
        }
        let dest: [u8; 16] = inner[24..40].try_into().ok()?;
        (IpAddr::from(dest), &inner[40..])
    } else {
        let first = *inner.first()?;
        if first >> 4 != 4 || inner.len() < 20 || inner[9] != 1 {
            return None;
        }
        let dest: [u8; 4] = inner[16..20].try_into().ok()?;
        (
            IpAddr::from(dest),
            inner.get(((first & 0x0f) as usize) * 4..)?,
        )
    };
    let want = if v6 { ECHO_REQUEST_V6 } else { ECHO_REQUEST_V4 };
    if echo.len() < HEADER_LEN || echo[0] != want {
        return None;
    }
    Some(ErrorReport {
        message,
        dest,
        ident: u16::from_be_bytes([echo[4], echo[5]]),
        seq: u16::from_be_bytes([echo[6], echo[7]]),
    })
}

const SO_EE_ORIGIN_ICMP: u8 = 2;
const SO_EE_ORIGIN_ICMP6: u8 = 3;
/// Size of struct sock_extended_err, which the offender's address follows.
const EXTENDED_ERR_LEN: usize = 16;

/// An ICMP error from the socket error queue (IP_RECVERR): its type, code
/// and the address that sent it.
#[derive(Debug, PartialEq, Eq)]
pub struct QueuedError {
    pub typ: u8,
    pub code: u8,
    pub from: IpAddr,
}

/// Parses the data of an IP_RECVERR or IPV6_RECVERR control message, a
/// struct sock_extended_err followed by the offender's sockaddr. Errors
/// that didn't come from an ICMP message, like a local EMSGSIZE, give None.
pub fn parse_extended_err(data: &[u8]) -> Option<QueuedError> {
    let origin = *data.get(4)?;
    if origin != SO_EE_ORIGIN_ICMP && origin != SO_EE_ORIGIN_ICMP6 {
        return None;
    }
    let (typ, code) = (*data.get(5)?, *data.get(6)?);
    let addr = data.get(EXTENDED_ERR_LEN..)?;
    let family = u16::from_ne_bytes([*addr.first()?, *addr.get(1)?]);
    let from = match family as libc::c_int {
        libc::AF_INET => {
            let ip: [u8; 4] = addr.get(4..8)?.try_into().ok()?;
            IpAddr::from(ip)
        }
        libc::AF_INET6 => {
            let ip: [u8; 16] = addr.get(8..24)?.try_into().ok()?;
            IpAddr::from(ip)
        }
        _ => return None,
    };
    Some(QueuedError { typ, code, from })
}

fn sockaddr_ip(sa: &libc::sockaddr_storage) -> Option<IpAddr> {
    match sa.ss_family as libc::c_int {
        libc::AF_INET => {
            // SAFETY: the family says this is a sockaddr_in, which fits in
            // sockaddr_storage.
            let sin = unsafe { &*(sa as *const _ as *const libc::sockaddr_in) };
            Some(IpAddr::from(
                u32::from_be(sin.sin_addr.s_addr).to_be_bytes(),
            ))
        }
        libc::AF_INET6 => {
            // SAFETY: as above, for sockaddr_in6.
            let sin6 = unsafe { &*(sa as *const _ as *const libc::sockaddr_in6) };
            Some(IpAddr::from(sin6.sin6_addr.s6_addr))
        }
        _ => None,
    }
}

/// Reads one message from the socket's error queue. Returns the echo
/// request it is about (as the kernel quotes it), where that was sent, and
/// the error, or None when the queue is empty.
fn recv_error_queue(sock: &Socket) -> Option<(Vec<u8>, Option<IpAddr>, Option<QueuedError>)> {
    let mut data = [0u8; 576];
    // Room for the extended error and an IPv6 sockaddr, 8 byte aligned.
    let mut control = [0u64; 64];
    // SAFETY: an all-zero sockaddr_storage and msghdr are valid.
    let mut name: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
    let mut iov = libc::iovec {
        iov_base: data.as_mut_ptr().cast(),
        iov_len: data.len(),
    };
    let mut msg: libc::msghdr = unsafe { std::mem::zeroed() };
    msg.msg_name = (&mut name as *mut libc::sockaddr_storage).cast();
    msg.msg_namelen = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
    msg.msg_iov = &mut iov;
    msg.msg_iovlen = 1;
    msg.msg_control = control.as_mut_ptr().cast();
    msg.msg_controllen = std::mem::size_of_val(&control) as _;
    // SAFETY: msg points at buffers that live for the call.
    let n = unsafe {
        libc::recvmsg(
            sock.as_raw_fd(),
            &mut msg,
            libc::MSG_ERRQUEUE | libc::MSG_DONTWAIT,
        )
    };
    if n < 0 {
        return None;
    }
    let mut err = None;
    // SAFETY: the control buffer was filled in by recvmsg, and the CMSG
    // macros keep within msg_controllen.
    unsafe {
        let mut cmsg = libc::CMSG_FIRSTHDR(&msg);
        while !cmsg.is_null() {
            let c = &*cmsg;
            if (c.cmsg_level == libc::IPPROTO_IP && c.cmsg_type == libc::IP_RECVERR)
                || (c.cmsg_level == libc::IPPROTO_IPV6 && c.cmsg_type == libc::IPV6_RECVERR)
            {
                let start = libc::CMSG_DATA(cmsg);
                let len = c.cmsg_len as usize - (start as usize - cmsg as usize);
                err = parse_extended_err(std::slice::from_raw_parts(start, len));
            }
            cmsg = libc::CMSG_NXTHDR(&msg, cmsg);
        }
    }
    let n = (n as usize).min(data.len());
    Some((data[..n].to_vec(), sockaddr_ip(&name), err))
}

/// Socket and packet options from the command line.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub force_raw: bool,
    pub payload_len: usize,
    pub interface: Option<String>,
    pub src: Option<IpAddr>,
    pub ttl: Option<u8>,
    pub tos: Option<u8>,
    pub dontfrag: bool,
    pub random: bool,
    pub fwmark: Option<u32>,
}

/// Fills `buf` with random bytes from the kernel. Falls back to a simple
/// generator if getrandom fails, since the data only has to look random.
fn fill_random(buf: &mut [u8]) {
    // SAFETY: buf is valid for writes of buf.len() bytes.
    let n = unsafe { libc::getrandom(buf.as_mut_ptr().cast(), buf.len(), libc::GRND_NONBLOCK) };
    if usize::try_from(n).is_ok_and(|n| n == buf.len()) {
        return;
    }
    xorshift_fill(buf, std::process::id().into());
}

fn xorshift_fill(buf: &mut [u8], seed: u64) {
    let mut x = seed | 1;
    for b in buf {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        *b = x as u8;
    }
}

fn setsockopt_int(
    sock: &Socket,
    level: libc::c_int,
    name: libc::c_int,
    value: libc::c_int,
) -> io::Result<()> {
    // SAFETY: value lives for the call and its size is passed along.
    let rc = unsafe {
        libc::setsockopt(
            sock.as_raw_fd(),
            level,
            name,
            (&value as *const libc::c_int).cast(),
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    if rc == 0 {
        Ok(())
    } else {
        Err(io::Error::last_os_error())
    }
}

/// Applies the -I, -S, -H, -O, -M and -k options to a new socket.
fn apply_options(sock: &Socket, v6: bool, opts: &Options) -> Result<()> {
    if let Some(name) = &opts.interface {
        sock.bind_device(Some(name.as_bytes()))
            .map_err(|e| anyhow!("cannot bind to interface {name}: {e}"))?;
    }
    if let Some(src) = opts.src.filter(|a| a.is_ipv6() == v6) {
        sock.bind(&SocketAddr::new(src, 0).into())
            .map_err(|e| anyhow!("cannot bind source address {src}: {e}"))?;
    }
    if let Some(ttl) = opts.ttl {
        let res = if v6 {
            sock.set_unicast_hops_v6(ttl.into())
        } else {
            sock.set_ttl_v4(ttl.into())
        };
        res.map_err(|e| anyhow!("cannot set TTL {ttl}: {e}"))?;
    }
    if let Some(tos) = opts.tos {
        let res = if v6 {
            sock.set_tclass_v6(tos.into())
        } else {
            sock.set_tos_v4(tos.into())
        };
        res.map_err(|e| anyhow!("cannot set type of service {tos}: {e}"))?;
    }
    if opts.dontfrag {
        let res = if v6 {
            setsockopt_int(
                sock,
                libc::IPPROTO_IPV6,
                libc::IPV6_MTU_DISCOVER,
                libc::IPV6_PMTUDISC_DO,
            )
        } else {
            setsockopt_int(
                sock,
                libc::IPPROTO_IP,
                libc::IP_MTU_DISCOVER,
                libc::IP_PMTUDISC_DO,
            )
        };
        res.map_err(|e| anyhow!("cannot set the Don't Fragment bit: {e}"))?;
    }
    if let Some(mark) = opts.fwmark {
        sock.set_mark(mark)
            .map_err(|e| anyhow!("cannot set fwmark {mark}: {e}; it needs CAP_NET_ADMIN"))?;
    }
    Ok(())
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
    random: bool,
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

fn open_socket(v6: bool, opts: &Options, notes: &mut Vec<String>) -> Result<IcmpSocket> {
    let force_raw = opts.force_raw;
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
    apply_options(&sock, v6, opts)?;
    // Datagram sockets only hear about ICMP errors through the error queue.
    // Raw sockets get the error messages themselves, like replies.
    if !raw {
        let res = if v6 {
            setsockopt_int(&sock, libc::IPPROTO_IPV6, libc::IPV6_RECVERR, 1)
        } else {
            setsockopt_int(&sock, libc::IPPROTO_IP, libc::IP_RECVERR, 1)
        };
        res.map_err(|e| anyhow!("cannot ask for ICMP errors on the {family} socket: {e}"))?;
    }
    Ok(IcmpSocket { sock, v6, raw })
}

fn is_denied(e: &io::Error) -> bool {
    matches!(
        e.raw_os_error(),
        Some(libc::EACCES) | Some(libc::EPERM) | Some(libc::EPROTONOSUPPORT)
    )
}

impl IcmpTransport {
    pub fn open(need_v4: bool, need_v6: bool, opts: &Options) -> Result<Self> {
        let mut notes = Vec::new();
        let v4 = if need_v4 {
            Some(open_socket(false, opts, &mut notes)?)
        } else {
            None
        };
        let v6 = if need_v6 {
            Some(open_socket(true, opts, &mut notes)?)
        } else {
            None
        };
        Ok(IcmpTransport {
            v4,
            v6,
            ident: (std::process::id() & 0xffff) as u16,
            payload_len: opts.payload_len,
            random: opts.random,
            buf: vec![MaybeUninit::uninit(); 65536],
            notes,
        })
    }

    /// Turns the datagram socket's queued ICMP errors into replies that
    /// carry the error.
    fn drain_errors(sock: &IcmpSocket, out: &mut Vec<Reply>) {
        while let Some((data, dest, err)) = recv_error_queue(&sock.sock) {
            let (Some(dest), Some(err)) = (dest, err) else {
                continue;
            };
            let want = if sock.v6 {
                ECHO_REQUEST_V6
            } else {
                ECHO_REQUEST_V4
            };
            if data.len() < HEADER_LEN || data[0] != want {
                continue;
            }
            let Some(message) = error_message(sock.v6, err.typ, err.code) else {
                continue;
            };
            out.push(Reply {
                from: dest,
                seq: Some(u16::from_be_bytes([data[6], data[7]])),
                bytes: 0,
                mac: None,
                at: Instant::now(),
                icmp_error: Some(IcmpError {
                    from: err.from,
                    message,
                    v6: sock.v6,
                }),
            });
        }
    }

    fn drain(sock: &IcmpSocket, ident: u16, buf: &mut [MaybeUninit<u8>], out: &mut Vec<Reply>) {
        if !sock.raw {
            Self::drain_errors(sock, out);
        }
        // A queued ICMP error also sets the socket error, which the next
        // read returns once. Read on past it, but not forever.
        let mut errors = 0;
        loop {
            let (n, from) = match sock.sock.recv_from(buf) {
                Ok(r) => r,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => return,
                Err(_) if errors < 8 => {
                    errors += 1;
                    continue;
                }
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
                // Raw sockets see ICMP errors as packets. Keep the ones about
                // our own echo requests.
                if let Some(e) = parse_icmp_error(data, sock.v6).filter(|_| sock.raw)
                    && e.ident == ident
                {
                    out.push(Reply {
                        from: e.dest,
                        seq: Some(e.seq),
                        bytes: 0,
                        mac: None,
                        at,
                        icmp_error: Some(IcmpError {
                            from: from.ip(),
                            message: e.message,
                            v6: sock.v6,
                        }),
                    });
                }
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
                icmp_error: None,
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
        let mut pkt = echo_request(sock.v6, self.ident, seq, self.payload_len);
        if self.random {
            fill_random(&mut pkt[HEADER_LEN..]);
            if !sock.v6 {
                pkt[2..4].fill(0);
                let sum = checksum(&pkt);
                pkt[2..4].copy_from_slice(&sum.to_be_bytes());
            }
        }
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
    use std::net::Ipv6Addr;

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

    fn getsockopt_int(sock: &Socket, level: libc::c_int, name: libc::c_int) -> libc::c_int {
        let mut v: libc::c_int = -1;
        let mut len = std::mem::size_of::<libc::c_int>() as libc::socklen_t;
        // SAFETY: v and len are valid for the call.
        let rc = unsafe {
            libc::getsockopt(
                sock.as_raw_fd(),
                level,
                name,
                (&mut v as *mut libc::c_int).cast(),
                &mut len,
            )
        };
        assert_eq!(rc, 0, "{}", io::Error::last_os_error());
        v
    }

    /// The options end up on the sockets. Skipped where no ICMP socket can
    /// be opened.
    #[test]
    fn options_are_set_on_the_sockets() {
        let opts = Options {
            payload_len: 8,
            src: Some("127.0.0.1".parse().unwrap()),
            ttl: Some(7),
            tos: Some(0x10),
            dontfrag: true,
            random: true,
            ..Options::default()
        };
        let Ok(mut t) = IcmpTransport::open(true, false, &opts) else {
            eprintln!("skipping: no ICMP socket");
            return;
        };
        let s = &t.v4.as_ref().unwrap().sock;
        assert_eq!(s.ttl_v4().unwrap(), 7);
        assert_eq!(s.tos_v4().unwrap(), 0x10);
        assert_eq!(
            getsockopt_int(s, libc::IPPROTO_IP, libc::IP_MTU_DISCOVER),
            libc::IP_PMTUDISC_DO
        );
        let local = s.local_addr().unwrap().as_socket().unwrap();
        assert_eq!(local.ip(), "127.0.0.1".parse::<IpAddr>().unwrap());
        // Random payloads still get replies, so the checksum is right.
        t.send("127.0.0.1".parse().unwrap(), 0, 1).unwrap();
        let mut got = Vec::new();
        for _ in 0..50 {
            got.extend(t.wait(Duration::from_millis(20)).unwrap());
            if !got.is_empty() {
                break;
            }
        }
        assert_eq!(got.len(), 1, "no reply to a random payload");
        assert_eq!(got[0].seq, Some(1));
    }

    #[test]
    fn options_v6() {
        let opts = Options {
            ttl: Some(9),
            tos: Some(0x20),
            dontfrag: true,
            ..Options::default()
        };
        let Ok(t) = IcmpTransport::open(false, true, &opts) else {
            eprintln!("skipping: no ICMPv6 socket");
            return;
        };
        let s = &t.v6.as_ref().unwrap().sock;
        assert_eq!(s.unicast_hops_v6().unwrap(), 9);
        assert_eq!(s.tclass_v6().unwrap(), 0x20);
        assert_eq!(
            getsockopt_int(s, libc::IPPROTO_IPV6, libc::IPV6_MTU_DISCOVER),
            libc::IPV6_PMTUDISC_DO
        );
    }

    #[test]
    fn option_errors_name_the_option() {
        for (opts, want) in [
            (
                Options {
                    interface: Some("nosuch0".into()),
                    ..Options::default()
                },
                "cannot bind to interface nosuch0",
            ),
            (
                Options {
                    src: Some("192.0.2.77".parse().unwrap()),
                    ..Options::default()
                },
                "cannot bind source address 192.0.2.77",
            ),
        ] {
            match IcmpTransport::open(true, false, &opts) {
                Ok(_) => panic!("{want}: opened"),
                Err(e) => {
                    let e = format!("{e:#}");
                    // No ICMP socket at all on this host.
                    if e.contains("ICMP") {
                        continue;
                    }
                    assert!(e.contains(want), "{e}");
                }
            }
        }
    }

    #[test]
    fn random_fill() {
        let mut a = [0u8; 64];
        fill_random(&mut a);
        let mut b = [0u8; 64];
        fill_random(&mut b);
        assert_ne!(a, b);
        fill_random(&mut []);

        // The fallback gives varied bytes too, whatever the seed.
        for seed in [0, 1, u64::MAX] {
            let mut c = [0u8; 64];
            xorshift_fill(&mut c, seed);
            let distinct: std::collections::HashSet<u8> = c.iter().copied().collect();
            assert!(distinct.len() > 32, "seed {seed}: {c:?}");
        }
    }

    #[test]
    fn setsockopt_errors_are_returned() {
        let sock = Socket::new(Domain::IPV4, Type::DGRAM, None).unwrap();
        let e = setsockopt_int(&sock, libc::IPPROTO_IP, -1, 1).unwrap_err();
        assert_eq!(e.raw_os_error(), Some(libc::ENOPROTOOPT));
        setsockopt_int(&sock, libc::IPPROTO_IP, libc::IP_TTL, 9).unwrap();
        assert_eq!(sock.ttl_v4().unwrap(), 9);
    }

    /// An IPv4 ICMP error as a raw socket gets it: IP header, the error's
    /// ICMP header, then the quoted IP header and echo request.
    fn error_packet_v4(typ: u8, code: u8, dest: [u8; 4], ident: u16, seq: u16) -> Vec<u8> {
        let mut pkt = vec![
            0x45, 0, 0, 0, 0, 0, 0, 0, 64, 1, 0, 0, 198, 51, 100, 1, 198, 51, 100, 1,
        ];
        pkt.extend_from_slice(&[typ, code, 0, 0, 0, 0, 0, 0]);
        let mut inner = vec![0x45, 0, 0, 84, 0, 0, 0, 0, 64, 1, 0, 0, 198, 51, 100, 1];
        inner.extend_from_slice(&dest);
        pkt.extend_from_slice(&inner);
        pkt.extend_from_slice(&echo_request(false, ident, seq, 0));
        pkt
    }

    fn error_packet_v6(typ: u8, code: u8, dest: Ipv6Addr, ident: u16, seq: u16) -> Vec<u8> {
        let mut pkt = vec![typ, code, 0, 0, 0, 0, 0, 0];
        let mut inner = vec![0x60, 0, 0, 0, 0, 16, 58, 64];
        inner.extend_from_slice(&"2001:db8::1".parse::<Ipv6Addr>().unwrap().octets());
        inner.extend_from_slice(&dest.octets());
        pkt.extend_from_slice(&inner);
        pkt.extend_from_slice(&echo_request(true, ident, seq, 0));
        pkt
    }

    #[test]
    fn error_messages_like_fping() {
        let m = |v6, t, c| error_message(v6, t, c).unwrap();
        assert_eq!(m(false, 3, 0), "ICMP Network Unreachable");
        assert_eq!(m(false, 3, 1), "ICMP Host Unreachable");
        assert_eq!(m(false, 3, 4), "ICMP Unreachable (Fragmentation Needed)");
        assert_eq!(
            m(false, 3, 13),
            "ICMP Unreachable (Communication Administratively Prohibited)"
        );
        assert_eq!(m(false, 3, 16), "ICMP Unreachable (Invalid Code)");
        assert_eq!(m(false, 11, 0), "ICMP Time Exceeded");
        assert_eq!(m(false, 12, 0), "ICMP Parameter Problem");
        assert_eq!(m(false, 4, 0), "ICMP Source Quench");
        assert_eq!(m(false, 5, 1), "ICMP Redirect");
        assert_eq!(
            m(true, 1, 3),
            "ICMPv6 Destination Unreachable (Address Unreachable)"
        );
        assert_eq!(m(true, 1, 9), "ICMPv6 Destination Unreachable (Code 9)");
        assert_eq!(m(true, 2, 0), "ICMPv6 Packet Too Big");
        assert_eq!(
            m(true, 3, 0),
            "ICMPv6 Time Exceeded (Hop Limit Exceeded in Transit)"
        );
        assert_eq!(
            m(true, 4, 1),
            "ICMPv6 Parameter Problem (Unrecognized Next Header)"
        );
        // Replies, requests and other types aren't errors.
        for (v6, t) in [
            (false, 0),
            (false, 8),
            (false, 13),
            (true, 128),
            (true, 129),
            (true, 135),
        ] {
            assert_eq!(error_message(v6, t, 0), None, "{v6} {t}");
        }
    }

    #[test]
    fn parse_error_v4() {
        let pkt = error_packet_v4(3, 1, [198, 51, 100, 7], 0x1234, 9);
        assert_eq!(
            parse_icmp_error(&pkt, false),
            Some(ErrorReport {
                message: "ICMP Host Unreachable".into(),
                dest: "198.51.100.7".parse().unwrap(),
                ident: 0x1234,
                seq: 9,
            })
        );
        // Cut short anywhere, or quoting something other than an echo
        // request, it is not ours.
        for n in 0..pkt.len() {
            assert_eq!(parse_icmp_error(&pkt[..n], false), None, "{n}");
        }
        let mut other = pkt.clone();
        other[48] = 0;
        assert_eq!(parse_icmp_error(&other, false), None);
        // An echo reply isn't an error.
        let mut reply = pkt.clone();
        reply[20] = 0;
        assert_eq!(parse_icmp_error(&reply, false), None);
    }

    #[test]
    fn parse_error_v6() {
        let dest: Ipv6Addr = "2001:db8::7".parse().unwrap();
        let pkt = error_packet_v6(1, 3, dest, 7, 65535);
        let e = parse_icmp_error(&pkt, true).unwrap();
        assert_eq!(
            e.message,
            "ICMPv6 Destination Unreachable (Address Unreachable)"
        );
        assert_eq!((e.dest, e.ident, e.seq), (IpAddr::V6(dest), 7, 65535));
        for n in 0..pkt.len() {
            assert_eq!(parse_icmp_error(&pkt[..n], true), None, "{n}");
        }
        // A quoted packet with an extension header first isn't read.
        let mut ext = pkt.clone();
        ext[8 + 6] = 0;
        assert_eq!(parse_icmp_error(&ext, true), None);
    }

    /// sock_extended_err as the kernel lays it out, then the offender.
    fn extended_err(origin: u8, typ: u8, code: u8, offender: &[u8]) -> Vec<u8> {
        let mut d = (libc::EHOSTUNREACH as u32).to_ne_bytes().to_vec();
        d.extend_from_slice(&[origin, typ, code, 0]);
        d.extend_from_slice(&[0; 8]);
        d.extend_from_slice(offender);
        d
    }

    #[test]
    fn parse_queued_errors() {
        let mut sin = (libc::AF_INET as u16).to_ne_bytes().to_vec();
        sin.extend_from_slice(&[0, 0, 198, 51, 100, 1, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(
            parse_extended_err(&extended_err(SO_EE_ORIGIN_ICMP, 3, 1, &sin)),
            Some(QueuedError {
                typ: 3,
                code: 1,
                from: "198.51.100.1".parse().unwrap(),
            })
        );
        let mut sin6 = (libc::AF_INET6 as u16).to_ne_bytes().to_vec();
        sin6.extend_from_slice(&[0; 6]);
        sin6.extend_from_slice(&"2001:db8::1".parse::<Ipv6Addr>().unwrap().octets());
        sin6.extend_from_slice(&[0; 4]);
        let e = parse_extended_err(&extended_err(SO_EE_ORIGIN_ICMP6, 1, 3, &sin6)).unwrap();
        assert_eq!(e.from, "2001:db8::1".parse::<IpAddr>().unwrap());
        assert_eq!((e.typ, e.code), (1, 3));
        // A local error, like EMSGSIZE, has no ICMP message behind it.
        assert_eq!(parse_extended_err(&extended_err(1, 0, 0, &sin)), None);
        // No offender address, or a cut short one.
        let unspec = [0u8; 16];
        assert_eq!(
            parse_extended_err(&extended_err(SO_EE_ORIGIN_ICMP, 3, 1, &unspec)),
            None
        );
        let full = extended_err(SO_EE_ORIGIN_ICMP, 3, 1, &sin);
        for n in 0..EXTENDED_ERR_LEN + 8 {
            assert_eq!(parse_extended_err(&full[..n]), None, "{n}");
        }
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

        /// Whatever an ICMP error quotes, parsing it returns instead of panicking.
        #[test]
        fn error_parsers_never_panic(
            buf in prop::collection::vec(any::<u8>(), 0..128),
            v6 in any::<bool>(),
        ) {
            if let Some(e) = parse_icmp_error(&buf, v6) {
                prop_assert_eq!(e.dest.is_ipv6(), v6);
            }
            let _ = parse_extended_err(&buf);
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
