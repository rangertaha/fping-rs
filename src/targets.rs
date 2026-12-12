use std::io::{BufRead, Read};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr, ToSocketAddrs};

use crate::UsageError;

/// Upper limit on generated targets, so a typo like /8 doesn't run away.
pub const MAX_TARGETS: u128 = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Any,
    V4,
    V6,
}

/// A target after expansion and name resolution.
#[derive(Debug, Clone)]
pub struct Target {
    pub name: String,
    pub resolved: Result<(IpAddr, u32), String>,
}

/// Expands CIDR blocks and start-end ranges. Returns None for a plain host.
pub fn expand_token(token: &str) -> Result<Option<Vec<IpAddr>>, UsageError> {
    if let Some((net, prefix)) = token.split_once('/') {
        if let Ok(net) = net.parse::<IpAddr>() {
            return cidr(net, prefix).map(Some);
        }
        return Err(UsageError(format!("invalid CIDR block: {token}")));
    }
    if let Some((start, end)) = token.split_once('-')
        && let Ok(start) = start.parse::<IpAddr>()
    {
        let end = range_end(start, end)
            .ok_or_else(|| UsageError(format!("invalid address range: {token}")))?;
        return range(start, end).map(Some);
    }
    Ok(None)
}

/// Handles `-g`: one CIDR block or range, or a start and an end address.
pub fn generate(args: &[String]) -> Result<Vec<IpAddr>, UsageError> {
    match args {
        [one] => expand_token(one)?
            .ok_or_else(|| UsageError(format!("-g needs a CIDR block or range, got {one}"))),
        [start, end] => {
            let start: IpAddr = start
                .parse()
                .map_err(|_| UsageError(format!("invalid start address: {start}")))?;
            let end: IpAddr = end
                .parse()
                .map_err(|_| UsageError(format!("invalid end address: {end}")))?;
            range(start, end)
        }
        _ => Err(UsageError(
            "-g takes a CIDR block, a range, or a start and end address".into(),
        )),
    }
}

// "10.0.0.20" or the last-octet shorthand "20" in "10.0.0.1-20".
fn range_end(start: IpAddr, end: &str) -> Option<IpAddr> {
    if let Ok(addr) = end.parse::<IpAddr>() {
        return Some(addr);
    }
    match start {
        IpAddr::V4(s) => {
            let last: u8 = end.parse().ok()?;
            let o = s.octets();
            Some(IpAddr::V4(Ipv4Addr::new(o[0], o[1], o[2], last)))
        }
        IpAddr::V6(_) => None,
    }
}

fn cidr(net: IpAddr, prefix: &str) -> Result<Vec<IpAddr>, UsageError> {
    let bad = || UsageError(format!("invalid prefix length: /{prefix}"));
    let prefix: u32 = prefix.parse().map_err(|_| bad())?;
    match net {
        IpAddr::V4(n) => {
            if prefix > 32 {
                return Err(bad());
            }
            let mask = if prefix == 0 {
                0
            } else {
                u32::MAX << (32 - prefix)
            };
            let first = u32::from(n) & mask;
            let last = first | !mask;
            // Skip the network and broadcast addresses, except for /31 and /32.
            let (first, last) = if prefix < 31 {
                (first + 1, last - 1)
            } else {
                (first, last)
            };
            span(first as u128, last as u128, |v| {
                IpAddr::V4(Ipv4Addr::from(v as u32))
            })
        }
        IpAddr::V6(n) => {
            if prefix > 128 {
                return Err(bad());
            }
            let mask = if prefix == 0 {
                0
            } else {
                u128::MAX << (128 - prefix)
            };
            let first = u128::from(n) & mask;
            span(first, first | !mask, |v| IpAddr::V6(Ipv6Addr::from(v)))
        }
    }
}

fn range(start: IpAddr, end: IpAddr) -> Result<Vec<IpAddr>, UsageError> {
    let (s, e) = match (start, end) {
        (IpAddr::V4(s), IpAddr::V4(e)) => (u32::from(s) as u128, u32::from(e) as u128),
        (IpAddr::V6(s), IpAddr::V6(e)) => (u128::from(s), u128::from(e)),
        _ => {
            return Err(UsageError(format!(
                "range mixes IPv4 and IPv6: {start} {end}"
            )));
        }
    };
    if s > e {
        return Err(UsageError(format!(
            "range start is after end: {start} {end}"
        )));
    }
    if start.is_ipv4() {
        span(s, e, |v| IpAddr::V4(Ipv4Addr::from(v as u32)))
    } else {
        span(s, e, |v| IpAddr::V6(Ipv6Addr::from(v)))
    }
}

fn span(first: u128, last: u128, make: impl Fn(u128) -> IpAddr) -> Result<Vec<IpAddr>, UsageError> {
    if first > last {
        return Ok(Vec::new());
    }
    if last - first >= MAX_TARGETS {
        return Err(UsageError(format!(
            "range too large (limit is {MAX_TARGETS} addresses)"
        )));
    }
    Ok((first..=last).map(make).collect())
}

/// Longest part of a line kept from a target list. The rest of a longer
/// line is skipped, so input without newlines (like /dev/zero) can't fill
/// memory.
pub const MAX_LINE: usize = 4096;

/// Reads one target per line. Blank lines and `#` comments are skipped.
/// A line that isn't UTF-8 becomes a name that won't resolve, instead of
/// failing the whole list. Stops after `max + 1` targets, which is enough
/// for the caller to see the list is too long.
pub fn read_list(mut reader: impl BufRead, max: usize) -> std::io::Result<Vec<String>> {
    let mut out = Vec::new();
    let mut buf = Vec::new();
    while out.len() <= max {
        buf.clear();
        let n = (&mut reader)
            .take(MAX_LINE as u64)
            .read_until(b'\n', &mut buf)?;
        if n == 0 {
            break;
        }
        if n == MAX_LINE && buf.last() != Some(&b'\n') {
            reader.skip_until(b'\n')?;
        }
        let line = String::from_utf8_lossy(&buf);
        let line = line.split('#').next().unwrap_or("").trim();
        if let Some(word) = line.split_whitespace().next() {
            out.push(word.to_string());
        }
    }
    Ok(out)
}

/// Resolves a host name or address literal to one address and IPv6 scope id.
pub fn resolve(name: &str, family: Family) -> Result<(IpAddr, u32), String> {
    let wanted = |a: &IpAddr| match family {
        Family::Any => true,
        Family::V4 => a.is_ipv4(),
        Family::V6 => a.is_ipv6(),
    };
    if let Ok(addr) = name.parse::<IpAddr>() {
        return if wanted(&addr) {
            Ok((addr, 0))
        } else {
            Err("Address family for hostname not supported".into())
        };
    }
    let addrs = (name, 0).to_socket_addrs().map_err(|e| {
        let msg = e.to_string();
        msg.strip_prefix("failed to lookup address information: ")
            .map(str::to_string)
            .unwrap_or(msg)
    })?;
    addrs
        .filter(|a| wanted(&a.ip()))
        .map(|a| match a {
            SocketAddr::V4(v4) => (IpAddr::V4(*v4.ip()), 0),
            SocketAddr::V6(v6) => (IpAddr::V6(*v6.ip()), v6.scope_id()),
        })
        .next()
        .ok_or_else(|| "no address for the requested family".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v4(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn cidr_v4_skips_network_and_broadcast() {
        let list = expand_token("192.0.2.0/30").unwrap().unwrap();
        assert_eq!(list, vec![v4("192.0.2.1"), v4("192.0.2.2")]);
        let list = expand_token("192.0.2.0/24").unwrap().unwrap();
        assert_eq!(list.len(), 254);
        assert_eq!(list[0], v4("192.0.2.1"));
        assert_eq!(list[253], v4("192.0.2.254"));
    }

    #[test]
    fn cidr_small_prefixes() {
        assert_eq!(
            expand_token("10.0.0.5/32").unwrap().unwrap(),
            vec![v4("10.0.0.5")]
        );
        assert_eq!(
            expand_token("10.0.0.4/31").unwrap().unwrap(),
            vec![v4("10.0.0.4"), v4("10.0.0.5")]
        );
        // Host bits in the network address are ignored.
        assert_eq!(expand_token("10.0.0.7/30").unwrap().unwrap().len(), 2);
    }

    #[test]
    fn cidr_v6() {
        let list = expand_token("2001:db8::/126").unwrap().unwrap();
        assert_eq!(list.len(), 4);
        assert_eq!(list[3], v4("2001:db8::3"));
    }

    #[test]
    fn cidr_errors() {
        assert!(expand_token("10.0.0.0/33").is_err());
        assert!(expand_token("10.0.0.0/x").is_err());
        assert!(expand_token("nothost/24").is_err());
        assert!(expand_token("10.0.0.0/8").is_err());
        assert!(expand_token("::/0").is_err());
    }

    #[test]
    fn ranges() {
        let list = expand_token("10.0.0.1-10.0.0.3").unwrap().unwrap();
        assert_eq!(list, vec![v4("10.0.0.1"), v4("10.0.0.2"), v4("10.0.0.3")]);
        let list = expand_token("10.0.0.250-252").unwrap().unwrap();
        assert_eq!(list.len(), 3);
        let list = expand_token("10.0.0.255-10.0.1.1").unwrap().unwrap();
        assert_eq!(list.len(), 3);
        assert_eq!(expand_token("::1-::2").unwrap().unwrap().len(), 2);
        assert!(expand_token("10.0.0.5-10.0.0.1").is_err());
        assert!(expand_token("10.0.0.1-::1").is_err());
        assert!(expand_token("10.0.0.1-300").is_err());
    }

    #[test]
    fn edge_prefixes() {
        // /0 would be every address, far over the limit.
        let err = expand_token("0.0.0.0/0").unwrap_err().0;
        assert!(err.starts_with("range too large"), "{err}");
        assert_eq!(
            expand_token("2001:db8::/129").unwrap_err().0,
            "invalid prefix length: /129"
        );
        assert_eq!(
            expand_token("2001:db8::5/128").unwrap().unwrap(),
            vec![v4("2001:db8::5")]
        );
        // The largest block allowed is exactly the limit.
        assert_eq!(
            expand_token("10.0.0.0/12").unwrap().unwrap().len() as u128,
            MAX_TARGETS - 2
        );
        assert_eq!(
            expand_token("2001:db8::/108").unwrap().unwrap().len() as u128,
            MAX_TARGETS
        );
        assert!(expand_token("2001:db8::/107").is_err());
    }

    #[test]
    fn range_shorthand_is_ipv4_only() {
        assert_eq!(
            expand_token("::1-5").unwrap_err().0,
            "invalid address range: ::1-5"
        );
        assert_eq!(
            expand_token("10.0.0.7-7").unwrap().unwrap(),
            vec![v4("10.0.0.7")]
        );
    }

    #[test]
    fn generate_errors() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            generate(&args(&["x", "10.0.0.1"])).unwrap_err().0,
            "invalid start address: x"
        );
        assert_eq!(
            generate(&args(&["10.0.0.1", "y"])).unwrap_err().0,
            "invalid end address: y"
        );
        assert_eq!(
            generate(&args(&["10.0.0.1", "::1"])).unwrap_err().0,
            "range mixes IPv4 and IPv6: 10.0.0.1 ::1"
        );
        assert_eq!(
            generate(&args(&["10.0.0.2", "10.0.0.1"])).unwrap_err().0,
            "range start is after end: 10.0.0.2 10.0.0.1"
        );
    }

    #[test]
    fn plain_hosts_are_not_expanded() {
        assert!(expand_token("localhost").unwrap().is_none());
        assert!(expand_token("my-host").unwrap().is_none());
        assert!(expand_token("127.0.0.1").unwrap().is_none());
        assert!(expand_token("::1").unwrap().is_none());
    }

    #[test]
    fn generate_args() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(generate(&args(&["127.0.0.0/30"])).unwrap().len(), 2);
        assert_eq!(
            generate(&args(&["127.0.0.1", "127.0.0.4"])).unwrap().len(),
            4
        );
        assert!(generate(&args(&["localhost"])).is_err());
        assert!(generate(&args(&[])).is_err());
        assert!(generate(&args(&["a", "b", "c"])).is_err());
    }

    #[test]
    fn list_parsing() {
        let input = "127.0.0.1\n\n# comment\n  ::1   extra\nlocalhost # trailing\n";
        let list = read_list(input.as_bytes(), 10).unwrap();
        assert_eq!(list, vec!["127.0.0.1", "::1", "localhost"]);
    }

    /// A list without newlines, like /dev/zero, must not be read into one
    /// endless line: only the start of a long line is kept.
    #[test]
    fn long_lines_are_cut() {
        let long = std::io::repeat(b'a').take(10 << 20);
        let input = long.chain(&b" 127.0.0.9\n127.0.0.1\n"[..]);
        let list = read_list(std::io::BufReader::new(input), 10).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0], "a".repeat(MAX_LINE));
        assert_eq!(list[1], "127.0.0.1");
    }

    /// Reading stops one entry past the limit, so the caller can refuse the
    /// list without holding all of an endless input.
    #[test]
    fn reading_stops_past_the_limit() {
        let input = "127.0.0.1\n127.0.0.2\n# skip\n127.0.0.3\n127.0.0.4\n";
        assert_eq!(
            read_list(input.as_bytes(), 2).unwrap(),
            vec!["127.0.0.1", "127.0.0.2", "127.0.0.3"]
        );
        assert_eq!(read_list(input.as_bytes(), 0).unwrap(), vec!["127.0.0.1"]);
    }

    #[test]
    fn list_with_invalid_utf8_keeps_other_lines() {
        let input: &[u8] = b"127.0.0.1\r\n\xff\xfe\n127.0.0.2\n";
        let list = read_list(input, 10).unwrap();
        assert_eq!(list, vec!["127.0.0.1", "\u{fffd}\u{fffd}", "127.0.0.2"]);
    }

    #[test]
    fn resolve_literals() {
        assert_eq!(
            resolve("127.0.0.1", Family::Any).unwrap().0,
            v4("127.0.0.1")
        );
        assert_eq!(resolve("::1", Family::V6).unwrap().0, v4("::1"));
        assert!(resolve("::1", Family::V4).is_err());
        assert!(resolve("127.0.0.1", Family::V6).is_err());
    }

    #[test]
    fn resolve_localhost() {
        let (addr, _) = resolve("localhost", Family::V4).unwrap();
        assert!(addr.is_loopback());
    }
}
