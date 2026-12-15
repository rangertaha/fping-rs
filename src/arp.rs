use std::ffi::CStr;
use std::io;
use std::net::{IpAddr, Ipv4Addr};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};

use crate::engine::{Reply, Transport};

const ETH_P_ARP: u16 = 0x0806;
const ETH_P_IP: u16 = 0x0800;
const HTYPE_ETHER: u16 = 1;
const OP_REQUEST: u16 = 1;
const OP_REPLY: u16 = 2;
pub const ARP_LEN: usize = 28;
const BROADCAST: [u8; 6] = [0xff; 6];

/// Builds an Ethernet/IPv4 ARP request (RFC 826).
pub fn request(sender_mac: [u8; 6], sender_ip: Ipv4Addr, target_ip: Ipv4Addr) -> [u8; ARP_LEN] {
    let mut p = [0u8; ARP_LEN];
    p[0..2].copy_from_slice(&HTYPE_ETHER.to_be_bytes());
    p[2..4].copy_from_slice(&ETH_P_IP.to_be_bytes());
    p[4] = 6;
    p[5] = 4;
    p[6..8].copy_from_slice(&OP_REQUEST.to_be_bytes());
    p[8..14].copy_from_slice(&sender_mac);
    p[14..18].copy_from_slice(&sender_ip.octets());
    p[24..28].copy_from_slice(&target_ip.octets());
    p
}

#[derive(Debug, PartialEq, Eq)]
pub struct ArpReply {
    pub sender_mac: [u8; 6],
    pub sender_ip: Ipv4Addr,
    pub target_ip: Ipv4Addr,
}

/// Parses an Ethernet/IPv4 ARP reply. Anything else returns None.
pub fn parse_reply(p: &[u8]) -> Option<ArpReply> {
    if p.len() < ARP_LEN {
        return None;
    }
    let be = |i: usize| u16::from_be_bytes([p[i], p[i + 1]]);
    if be(0) != HTYPE_ETHER || be(2) != ETH_P_IP || p[4] != 6 || p[5] != 4 || be(6) != OP_REPLY {
        return None;
    }
    let ip = |i: usize| Ipv4Addr::new(p[i], p[i + 1], p[i + 2], p[i + 3]);
    Some(ArpReply {
        sender_mac: p[8..14].try_into().ok()?,
        sender_ip: ip(14),
        target_ip: ip(24),
    })
}

pub fn format_mac(mac: &[u8; 6]) -> String {
    mac.iter()
        .map(|b| format!("{b:02x}"))
        .collect::<Vec<_>>()
        .join(":")
}

#[derive(Debug, Clone, Default)]
pub struct Interface {
    pub name: String,
    pub index: u32,
    pub flags: u32,
    pub mac: Option<[u8; 6]>,
    pub addr: Option<(Ipv4Addr, Ipv4Addr)>,
}

impl Interface {
    pub fn contains(&self, ip: Ipv4Addr) -> bool {
        match self.addr {
            Some((addr, mask)) => {
                let m = u32::from(mask);
                u32::from(addr) & m == u32::from(ip) & m
            }
            None => false,
        }
    }
}

/// Lists interfaces with their MAC and first IPv4 address, via getifaddrs(3).
pub fn interfaces() -> io::Result<Vec<Interface>> {
    let mut list: Vec<Interface> = Vec::new();
    let mut head: *mut libc::ifaddrs = std::ptr::null_mut();
    // SAFETY: getifaddrs fills head with a list we free below.
    if unsafe { libc::getifaddrs(&mut head) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let mut cur = head;
    while !cur.is_null() {
        // SAFETY: cur is a node of the list returned by getifaddrs.
        let ifa = unsafe { &*cur };
        cur = ifa.ifa_next;
        if ifa.ifa_addr.is_null() || ifa.ifa_name.is_null() {
            continue;
        }
        // SAFETY: ifa_name is a NUL-terminated string owned by the list.
        let name = unsafe { CStr::from_ptr(ifa.ifa_name) }
            .to_string_lossy()
            .into_owned();
        let pos = match list.iter().position(|i| i.name == name) {
            Some(p) => p,
            None => {
                list.push(Interface {
                    name: name.clone(),
                    flags: ifa.ifa_flags,
                    ..Default::default()
                });
                list.len() - 1
            }
        };
        let entry = &mut list[pos];
        // SAFETY: ifa_addr is non-null and sa_family tells us the real type.
        let family = unsafe { (*ifa.ifa_addr).sa_family } as i32;
        match family {
            libc::AF_PACKET => {
                let ll = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_ll) };
                entry.index = ll.sll_ifindex as u32;
                if ll.sll_halen == 6 {
                    entry.mac = ll.sll_addr[..6].try_into().ok();
                }
            }
            libc::AF_INET if entry.addr.is_none() && !ifa.ifa_netmask.is_null() => {
                let sin = unsafe { &*(ifa.ifa_addr as *const libc::sockaddr_in) };
                let mask = unsafe { &*(ifa.ifa_netmask as *const libc::sockaddr_in) };
                entry.addr = Some((
                    Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr)),
                    Ipv4Addr::from(u32::from_be(mask.sin_addr.s_addr)),
                ));
            }
            _ => {}
        }
    }
    // SAFETY: head came from getifaddrs and is freed once.
    unsafe { libc::freeifaddrs(head) };
    Ok(list)
}

/// Picks the interface named by -I, or the one whose subnet holds the target.
pub fn pick_interface(
    list: &[Interface],
    name: Option<&str>,
    target: Ipv4Addr,
) -> Result<Interface> {
    let iface = match name {
        Some(n) => list
            .iter()
            .find(|i| i.name == n)
            .ok_or_else(|| anyhow!("interface {n} not found"))?,
        None => list
            .iter()
            .find(|i| i.flags & libc::IFF_LOOPBACK as u32 == 0 && i.contains(target))
            .ok_or_else(|| {
                anyhow!("no local interface has a subnet containing {target}, use -I to pick one")
            })?,
    };
    if iface.flags & (libc::IFF_LOOPBACK | libc::IFF_NOARP) as u32 != 0 {
        bail!("interface {} does not use ARP", iface.name);
    }
    if iface.flags & libc::IFF_UP as u32 == 0 {
        bail!("interface {} is down", iface.name);
    }
    if iface.mac.is_none() || iface.addr.is_none() || iface.index == 0 {
        bail!("interface {} has no MAC or IPv4 address", iface.name);
    }
    Ok(iface.clone())
}

/// Without -I every target has to be on the subnet of the interface picked
/// for the first one: a request for any other address goes out on the wrong
/// link and can never be answered there.
pub fn check_same_subnet(iface: &Interface, targets: &[Ipv4Addr]) -> Result<()> {
    match targets.iter().find(|&&t| !iface.contains(t)) {
        Some(t) => bail!(
            "{t} is not on the subnet of {} ({}), ping it separately or use -I to pick an interface",
            iface.name,
            iface
                .addr
                .map(|(a, m)| format!("{a}/{}", u32::from(m).count_ones()))
                .unwrap_or_default()
        ),
        None => Ok(()),
    }
}

/// ARP requests over an AF_PACKET datagram socket. Needs CAP_NET_RAW.
pub struct ArpTransport {
    fd: OwnedFd,
    pub iface: Interface,
    mac: [u8; 6],
    ip: Ipv4Addr,
}

fn packet_addr(index: u32, dest: [u8; 6]) -> libc::sockaddr_ll {
    // SAFETY: sockaddr_ll is plain data; all-zero is a valid value.
    let mut sa: libc::sockaddr_ll = unsafe { std::mem::zeroed() };
    sa.sll_family = libc::AF_PACKET as u16;
    sa.sll_protocol = ETH_P_ARP.to_be();
    sa.sll_ifindex = index as i32;
    sa.sll_halen = 6;
    sa.sll_addr[..6].copy_from_slice(&dest);
    sa
}

impl ArpTransport {
    /// Opens the socket first so a missing privilege is reported before anything else.
    pub fn open(iface_name: Option<&str>, first_target: Ipv4Addr) -> Result<Self> {
        // SAFETY: plain socket(2) call; the fd is owned below.
        let fd = unsafe {
            libc::socket(
                libc::AF_PACKET,
                libc::SOCK_DGRAM | libc::SOCK_NONBLOCK | libc::SOCK_CLOEXEC,
                ETH_P_ARP.to_be() as i32,
            )
        };
        if fd < 0 {
            let e = io::Error::last_os_error();
            if matches!(e.raw_os_error(), Some(libc::EPERM) | Some(libc::EACCES)) {
                bail!(
                    "ARP mode needs a packet socket, which needs CAP_NET_RAW ({e}). \
                     Run as root or: sudo setcap cap_net_raw+ep {}",
                    exe_path()
                );
            }
            bail!("cannot open packet socket: {e}");
        }
        // SAFETY: fd is a fresh descriptor we own.
        let fd = unsafe { OwnedFd::from_raw_fd(fd) };

        let iface = pick_interface(&interfaces()?, iface_name, first_target)?;
        let sa = packet_addr(iface.index, [0; 6]);
        // SAFETY: sa is a valid sockaddr_ll for the duration of the call.
        let rc = unsafe {
            libc::bind(
                fd.as_raw_fd(),
                &sa as *const _ as *const libc::sockaddr,
                std::mem::size_of::<libc::sockaddr_ll>() as u32,
            )
        };
        if rc < 0 {
            bail!(
                "cannot bind to {}: {}",
                iface.name,
                io::Error::last_os_error()
            );
        }
        let mac = iface.mac.unwrap();
        let ip = iface.addr.unwrap().0;
        Ok(ArpTransport { fd, iface, mac, ip })
    }
}

pub fn exe_path() -> String {
    std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| "fping-rs".into())
}

impl Transport for ArpTransport {
    fn send(&mut self, addr: IpAddr, _scope: u32, _seq: u16) -> io::Result<()> {
        let IpAddr::V4(target) = addr else {
            return Err(io::Error::other("ARP only supports IPv4"));
        };
        let pkt = request(self.mac, self.ip, target);
        let sa = packet_addr(self.iface.index, BROADCAST);
        // SAFETY: pkt and sa are valid for the duration of the call.
        let rc = unsafe {
            libc::sendto(
                self.fd.as_raw_fd(),
                pkt.as_ptr() as *const libc::c_void,
                pkt.len(),
                0,
                &sa as *const _ as *const libc::sockaddr,
                std::mem::size_of::<libc::sockaddr_ll>() as u32,
            )
        };
        if rc < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(())
    }

    fn wait(&mut self, timeout: Duration) -> io::Result<Vec<Reply>> {
        let mut fds = [libc::pollfd {
            fd: self.fd.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        }];
        crate::engine::poll(&mut fds, timeout)?;
        let mut out = Vec::new();
        let mut buf = [0u8; 1500];
        loop {
            // SAFETY: buf is valid for writes of buf.len() bytes.
            let n = unsafe {
                libc::recv(
                    self.fd.as_raw_fd(),
                    buf.as_mut_ptr() as *mut libc::c_void,
                    buf.len(),
                    libc::MSG_DONTWAIT,
                )
            };
            if n < 0 {
                break;
            }
            let at = Instant::now();
            if let Some(r) = parse_reply(&buf[..n as usize])
                && r.target_ip == self.ip
            {
                out.push(Reply {
                    from: IpAddr::V4(r.sender_ip),
                    seq: None,
                    bytes: n as usize,
                    mac: Some(r.sender_mac),
                    at,
                    icmp_error: None,
                });
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAC: [u8; 6] = [0x02, 0x00, 0x00, 0xaa, 0xbb, 0xcc];

    #[test]
    fn request_layout() {
        let p = request(MAC, Ipv4Addr::new(10, 0, 0, 1), Ipv4Addr::new(10, 0, 0, 2));
        assert_eq!(&p[0..8], &[0, 1, 8, 0, 6, 4, 0, 1]);
        assert_eq!(&p[8..14], &MAC);
        assert_eq!(&p[14..18], &[10, 0, 0, 1]);
        assert_eq!(&p[18..24], &[0; 6]);
        assert_eq!(&p[24..28], &[10, 0, 0, 2]);
    }

    #[test]
    fn parse_reply_roundtrip() {
        let mut p = request(MAC, Ipv4Addr::new(10, 0, 0, 2), Ipv4Addr::new(10, 0, 0, 1));
        // A request is not a reply.
        assert!(parse_reply(&p).is_none());
        p[7] = 2;
        let r = parse_reply(&p).unwrap();
        assert_eq!(r.sender_mac, MAC);
        assert_eq!(r.sender_ip, Ipv4Addr::new(10, 0, 0, 2));
        assert_eq!(r.target_ip, Ipv4Addr::new(10, 0, 0, 1));
        assert!(parse_reply(&p[..27]).is_none());
        p[2] = 0x86;
        assert!(parse_reply(&p).is_none());
    }

    #[test]
    fn mac_format() {
        assert_eq!(format_mac(&MAC), "02:00:00:aa:bb:cc");
    }

    fn iface(name: &str, flags: u32, addr: &str, mask: &str) -> Interface {
        Interface {
            name: name.into(),
            index: 2,
            flags,
            mac: Some(MAC),
            addr: Some((addr.parse().unwrap(), mask.parse().unwrap())),
        }
    }

    #[test]
    fn interface_selection() {
        let up = libc::IFF_UP as u32;
        let list = vec![
            iface(
                "lo",
                up | libc::IFF_LOOPBACK as u32,
                "127.0.0.1",
                "255.0.0.0",
            ),
            iface("eth0", up, "10.1.0.5", "255.255.255.0"),
            iface("eth1", 0, "10.2.0.5", "255.255.255.0"),
        ];
        let t = |s: &str| s.parse::<Ipv4Addr>().unwrap();
        assert_eq!(
            pick_interface(&list, None, t("10.1.0.9")).unwrap().name,
            "eth0"
        );
        assert!(pick_interface(&list, None, t("10.3.0.1")).is_err());
        assert!(pick_interface(&list, None, t("127.0.0.1")).is_err());
        assert!(pick_interface(&list, Some("lo"), t("127.0.0.1")).is_err());
        assert!(pick_interface(&list, Some("eth1"), t("10.2.0.1")).is_err());
        assert!(pick_interface(&list, Some("nope"), t("10.2.0.1")).is_err());
        assert_eq!(
            pick_interface(&list, Some("eth0"), t("10.9.9.9"))
                .unwrap()
                .name,
            "eth0"
        );
    }

    #[test]
    fn interface_errors_name_the_problem() {
        let up = libc::IFF_UP as u32;
        let t = |s: &str| s.parse::<Ipv4Addr>().unwrap();
        let err = |list: &[Interface], name, target| {
            pick_interface(list, name, t(target))
                .unwrap_err()
                .to_string()
        };
        let mut tun = iface("tun0", up, "10.4.0.1", "255.255.255.0");
        tun.mac = None;
        assert_eq!(
            err(&[tun], None, "10.4.0.2"),
            "interface tun0 has no MAC or IPv4 address"
        );
        let noarp = iface(
            "wg0",
            up | libc::IFF_NOARP as u32,
            "10.5.0.1",
            "255.255.255.0",
        );
        assert_eq!(
            err(&[noarp], None, "10.5.0.2"),
            "interface wg0 does not use ARP"
        );
        let down = iface("eth1", 0, "10.2.0.5", "255.255.255.0");
        assert_eq!(err(&[down], None, "10.2.0.9"), "interface eth1 is down");
        assert_eq!(
            err(&[], Some("nope"), "10.2.0.9"),
            "interface nope not found"
        );
        assert_eq!(
            err(&[], None, "10.2.0.9"),
            "no local interface has a subnet containing 10.2.0.9, use -I to pick one"
        );
        // No address at all never contains a target.
        let mut bare = iface("eth2", up, "10.6.0.1", "255.255.255.0");
        bare.addr = None;
        assert!(!bare.contains(t("10.6.0.1")));
    }

    #[test]
    fn targets_must_share_the_interface_subnet() {
        let eth0 = iface("eth0", libc::IFF_UP as u32, "10.1.0.5", "255.255.255.0");
        let t = |s: &str| s.parse::<Ipv4Addr>().unwrap();
        assert!(check_same_subnet(&eth0, &[t("10.1.0.9"), t("10.1.0.200")]).is_ok());
        let err = check_same_subnet(&eth0, &[t("10.1.0.9"), t("10.2.0.7")])
            .unwrap_err()
            .to_string();
        assert!(
            err.starts_with("10.2.0.7 is not on the subnet of eth0 (10.1.0.5/24)"),
            "{err}"
        );
    }

    #[test]
    fn lists_loopback() {
        let list = interfaces().unwrap();
        assert!(
            list.iter()
                .any(|i| i.flags & libc::IFF_LOOPBACK as u32 != 0)
        );
    }
}

#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(256))]

        #[test]
        fn request_reply_round_trip(mac in any::<[u8; 6]>(), from in any::<u32>(), to in any::<u32>()) {
            let (from, to) = (Ipv4Addr::from(from), Ipv4Addr::from(to));
            let mut p = request(mac, from, to);
            prop_assert!(parse_reply(&p).is_none());
            p[7] = OP_REPLY as u8;
            let want = ArpReply { sender_mac: mac, sender_ip: from, target_ip: to };
            prop_assert_eq!(parse_reply(&p), Some(want));
        }

        #[test]
        fn parser_never_panics(buf in prop::collection::vec(any::<u8>(), 0..64)) {
            if let Some(r) = parse_reply(&buf) {
                prop_assert!(buf.len() >= ARP_LEN);
                prop_assert_eq!(&buf[8..14], &r.sender_mac[..]);
            }
        }

        #[test]
        fn mac_text_round_trip(mac in any::<[u8; 6]>()) {
            let s = format_mac(&mac);
            prop_assert_eq!(s.len(), 17);
            let back: Vec<u8> = s.split(':').map(|b| u8::from_str_radix(b, 16).unwrap()).collect();
            prop_assert_eq!(back, mac.to_vec());
        }

        #[test]
        fn contains_matches_mask(addr in any::<u32>(), ip in any::<u32>(), prefix in 0u32..=32) {
            let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) };
            let iface = Interface {
                addr: Some((Ipv4Addr::from(addr), Ipv4Addr::from(mask))),
                ..Default::default()
            };
            let same = (addr ^ ip) & mask == 0;
            prop_assert_eq!(iface.contains(Ipv4Addr::from(ip)), same);
            prop_assert!(iface.contains(Ipv4Addr::from(addr)));
        }
    }
}
