use std::io::{BufRead, Read};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::UsageError;

/// Upper limit on generated targets, so a typo like /8 doesn't run away.
pub const MAX_TARGETS: usize = 1 << 20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    Any,
    V4,
    V6,
}

/// A target after expansion and name resolution: one address, or with -m
/// every address of the name.
#[derive(Debug, Clone)]
pub struct Target {
    pub name: String,
    pub resolved: Result<Vec<(IpAddr, u32)>, String>,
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
    if last - first >= MAX_TARGETS as u128 {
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

/// Most name lookups run at once.
pub const LOOKUP_THREADS: usize = 16;

/// Calls `f` on each item from up to `threads` threads and returns the
/// results in the order of the items, so slow DNS lookups overlap but the
/// output keeps the order the targets were given in. Runs on the calling
/// thread if no thread can be started.
pub fn par_map<T: Sync, R: Send>(
    items: &[T],
    threads: usize,
    f: impl Fn(&T) -> R + Sync,
) -> Vec<R> {
    let threads = threads.min(items.len());
    if threads <= 1 {
        return items.iter().map(f).collect();
    }
    let next = AtomicUsize::new(0);
    // Each worker takes the next item until none are left.
    let work = || {
        let mut done = Vec::new();
        loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            let Some(item) = items.get(i) else {
                return done;
            };
            done.push((i, f(item)));
        }
    };
    let mut out: Vec<Option<R>> = items.iter().map(|_| None).collect();
    std::thread::scope(|s| {
        let workers: Vec<_> = (0..threads)
            .map_while(|_| std::thread::Builder::new().spawn_scoped(s, work).ok())
            .collect();
        let mut done = if workers.is_empty() {
            work()
        } else {
            Vec::new()
        };
        for w in workers {
            // A panic in `f` is passed on, as it would be without threads.
            done.extend(w.join().unwrap_or_else(|e| std::panic::resume_unwind(e)));
        }
        for (i, r) in done {
            out[i] = Some(r);
        }
    });
    out.into_iter()
        .map(|r| r.expect("every item was mapped"))
        .collect()
}

/// Resolves a host name or address literal to one address and IPv6 scope id.
pub fn resolve(name: &str, family: Family) -> Result<(IpAddr, u32), String> {
    resolve_all(name, family).map(|list| list[0])
}

/// Resolves a host name or address literal to all its addresses, in the
/// resolver's order and each once. Never returns an empty list. Like
/// fping, -4 and -6 are passed to the resolver, so its errors are the
/// ones fping prints.
pub fn resolve_all(name: &str, family: Family) -> Result<Vec<(IpAddr, u32)>, String> {
    if let Ok(addr) = name.parse::<IpAddr>() {
        let wanted = match family {
            Family::Any => true,
            Family::V4 => addr.is_ipv4(),
            Family::V6 => addr.is_ipv6(),
        };
        if wanted {
            return Ok(vec![(addr, 0)]);
        }
    }
    let list = getaddrinfo(name, family).map_err(|e| {
        // musl has no EAI_ADDRFAMILY and says the name doesn't resolve.
        if e == libc::EAI_NONAME && name.parse::<IpAddr>().is_ok() {
            gai_message(EAI_ADDRFAMILY)
        } else {
            gai_message(e)
        }
    })?;
    if list.is_empty() {
        return Err("no address for the requested family".into());
    }
    Ok(list)
}

/// glibc's value, which the libc crate doesn't define.
const EAI_ADDRFAMILY: libc::c_int = -9;

/// A getaddrinfo error worded as glibc's gai_strerror words it, as fping
/// prints it, also in the static musl build whose own wording differs.
fn gai_message(code: libc::c_int) -> String {
    let msg = match code {
        libc::EAI_SYSTEM => return std::io::Error::last_os_error().to_string(),
        libc::EAI_NONAME => "Name or service not known",
        libc::EAI_AGAIN => "Temporary failure in name resolution",
        libc::EAI_FAIL => "Non-recoverable failure in name resolution",
        libc::EAI_NODATA => "No address associated with hostname",
        EAI_ADDRFAMILY => "Address family for hostname not supported",
        libc::EAI_FAMILY => "ai_family not supported",
        libc::EAI_MEMORY => "Memory allocation failure",
        libc::EAI_BADFLAGS => "Bad value for ai_flags",
        libc::EAI_SERVICE => "Servname not supported for ai_socktype",
        libc::EAI_SOCKTYPE => "ai_socktype not supported",
        libc::EAI_OVERFLOW => "Result too large for supplied buffer",
        _ => {
            // SAFETY: gai_strerror returns a static NUL terminated string.
            let msg = unsafe { std::ffi::CStr::from_ptr(libc::gai_strerror(code)) };
            return msg.to_string_lossy().into_owned();
        }
    };
    msg.to_string()
}

/// getaddrinfo(3) for one family, or both. Returns each address once, or
/// the error code.
fn getaddrinfo(name: &str, family: Family) -> Result<Vec<(IpAddr, u32)>, libc::c_int> {
    let c_name = std::ffi::CString::new(name).map_err(|_| libc::EAI_NONAME)?;
    // SAFETY: an all-zero addrinfo is a valid "no hints" value.
    let mut hints: libc::addrinfo = unsafe { std::mem::zeroed() };
    hints.ai_family = match family {
        Family::Any => libc::AF_UNSPEC,
        Family::V4 => libc::AF_INET,
        Family::V6 => libc::AF_INET6,
    };
    hints.ai_socktype = libc::SOCK_STREAM;
    let mut res: *mut libc::addrinfo = std::ptr::null_mut();
    // SAFETY: c_name and hints live for the call, and res is freed below.
    let rc = unsafe { libc::getaddrinfo(c_name.as_ptr(), std::ptr::null(), &hints, &mut res) };
    if rc != 0 {
        return Err(rc);
    }
    let mut list: Vec<(IpAddr, u32)> = Vec::new();
    let mut cur = res;
    while !cur.is_null() {
        // SAFETY: cur is a node of the list getaddrinfo returned.
        let ai = unsafe { &*cur };
        cur = ai.ai_next;
        if ai.ai_addr.is_null() {
            continue;
        }
        let a = match ai.ai_family {
            libc::AF_INET => {
                // SAFETY: the family says ai_addr is a sockaddr_in.
                let sin = unsafe { &*(ai.ai_addr as *const libc::sockaddr_in) };
                (
                    IpAddr::V4(Ipv4Addr::from(u32::from_be(sin.sin_addr.s_addr))),
                    0,
                )
            }
            libc::AF_INET6 => {
                // SAFETY: the family says ai_addr is a sockaddr_in6.
                let sin6 = unsafe { &*(ai.ai_addr as *const libc::sockaddr_in6) };
                (
                    IpAddr::V6(Ipv6Addr::from(sin6.sin6_addr.s6_addr)),
                    sin6.sin6_scope_id,
                )
            }
            _ => continue,
        };
        if !list.contains(&a) {
            list.push(a);
        }
    }
    // SAFETY: res came from a successful getaddrinfo and is freed once.
    unsafe { libc::freeaddrinfo(res) };
    Ok(list)
}

/// The name an address resolves back to (-n, -d), if it has one.
pub fn reverse(addr: IpAddr, scope: u32) -> Option<String> {
    let sa: socket2::SockAddr = match addr {
        IpAddr::V4(a) => SocketAddr::from((a, 0)).into(),
        IpAddr::V6(a) => SocketAddr::V6(std::net::SocketAddrV6::new(a, 0, 0, scope)).into(),
    };
    let mut host = [0 as libc::c_char; libc::NI_MAXHOST as usize];
    // SAFETY: sa is a valid socket address of the given length, and host
    // is a writable buffer of the given size.
    let rc = unsafe {
        libc::getnameinfo(
            sa.as_ptr().cast(),
            sa.len(),
            host.as_mut_ptr(),
            host.len() as libc::socklen_t,
            std::ptr::null_mut(),
            0,
            libc::NI_NAMEREQD,
        )
    };
    if rc != 0 {
        return None;
    }
    // SAFETY: getnameinfo wrote a NUL terminated string into host.
    let name = unsafe { std::ffi::CStr::from_ptr(host.as_ptr()) };
    Some(name.to_string_lossy().into_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    fn v4(s: &str) -> IpAddr {
        s.parse().unwrap()
    }

    #[test]
    fn par_map_keeps_order() {
        let items: Vec<u32> = (0..1000).collect();
        for threads in [0, 1, 4, 16, 2000] {
            let got = par_map(&items, threads, |i| i * 2);
            assert_eq!(
                got,
                items.iter().map(|i| i * 2).collect::<Vec<_>>(),
                "{threads}"
            );
        }
        assert!(par_map(&[] as &[u32], 16, |i| *i).is_empty());
    }

    /// Slow lookups overlap: 16 that take 100 ms each finish in well under
    /// the 1.6 s they would take one after another.
    #[test]
    fn par_map_overlaps_slow_calls() {
        let items: Vec<u32> = (0..16).collect();
        let start = Instant::now();
        let got = par_map(&items, LOOKUP_THREADS, |i| {
            std::thread::sleep(Duration::from_millis(100));
            *i
        });
        assert_eq!(got, items);
        assert!(
            start.elapsed() < Duration::from_millis(800),
            "{:?}",
            start.elapsed()
        );
    }

    #[test]
    #[should_panic(expected = "lookup 7 failed")]
    fn par_map_passes_on_panics() {
        let items: Vec<u32> = (0..20).collect();
        par_map(&items, 4, |&i| {
            if i == 7 {
                panic!("lookup {i} failed");
            }
            i
        });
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
            expand_token("10.0.0.0/12").unwrap().unwrap().len(),
            MAX_TARGETS - 2
        );
        assert_eq!(
            expand_token("2001:db8::/108").unwrap().unwrap().len(),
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
        assert_eq!(
            resolve_all("::1", Family::Any).unwrap(),
            vec![(v4("::1"), 0)]
        );
        assert!(resolve("::1", Family::V4).is_err());
        assert!(resolve("127.0.0.1", Family::V6).is_err());
    }

    /// Errors are worded like glibc's, as fping prints them, also when
    /// built against musl.
    #[test]
    fn resolver_errors_worded_like_fping() {
        assert_eq!(gai_message(libc::EAI_NONAME), "Name or service not known");
        assert_eq!(
            gai_message(libc::EAI_AGAIN),
            "Temporary failure in name resolution"
        );
        assert_eq!(
            gai_message(libc::EAI_NODATA),
            "No address associated with hostname"
        );
        for (name, family) in [("::1", Family::V4), ("127.0.0.1", Family::V6)] {
            assert_eq!(
                resolve(name, family).unwrap_err(),
                "Address family for hostname not supported"
            );
        }
    }

    /// -4 and -6 go to the resolver as hints, like fping, so its answers
    /// and errors are fping's. glibc maps an IPv4-mapped literal to IPv4.
    #[test]
    #[cfg(target_env = "gnu")]
    fn resolve_passes_family_to_resolver() {
        assert_eq!(
            resolve_all("::ffff:127.0.0.1", Family::V4).unwrap(),
            vec![(v4("127.0.0.1"), 0)]
        );
        assert_eq!(
            resolve("127.0.0.1", Family::V6).unwrap_err(),
            "Address family for hostname not supported"
        );
    }

    #[test]
    fn resolve_localhost() {
        let (addr, _) = resolve("localhost", Family::V4).unwrap();
        assert!(addr.is_loopback());
        // glibc hands out each address once per socket type; we keep one.
        let all = resolve_all("localhost", Family::V4).unwrap();
        assert_eq!(all.len(), 1, "{all:?}");
    }

    #[test]
    fn reverse_lookup() {
        // /etc/hosts has a name for 127.0.0.1 on any usual system; no DNS.
        if let Some(name) = reverse(v4("127.0.0.1"), 0) {
            assert!(!name.is_empty() && name != "127.0.0.1", "{name}");
        }
        if let Some(name) = reverse(v4("::1"), 0) {
            assert!(!name.is_empty() && name != "::1", "{name}");
        }
        // Addresses without a name are tested end to end in a namespace,
        // where the lookup can't reach a DNS server.
    }
}

#[cfg(test)]
mod props {
    use super::*;
    use proptest::prelude::*;

    fn v4s(list: &[IpAddr]) -> Vec<u32> {
        list.iter()
            .map(|a| match a {
                IpAddr::V4(a) => u32::from(*a),
                IpAddr::V6(_) => panic!("IPv6 in an IPv4 list: {a}"),
            })
            .collect()
    }

    fn v6s(list: &[IpAddr]) -> Vec<u128> {
        list.iter()
            .map(|a| match a {
                IpAddr::V6(a) => u128::from(*a),
                IpAddr::V4(_) => panic!("IPv4 in an IPv6 list: {a}"),
            })
            .collect()
    }

    /// The words read_list should find, worked out line by line.
    fn reference_words(text: &str) -> Vec<String> {
        text.split('\n')
            .filter_map(|l| {
                let l = &l[..l.find('#').unwrap_or(l.len())];
                l.split_whitespace().next().map(str::to_string)
            })
            .collect()
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]

        /// Whatever the number of items and threads, every item is mapped
        /// once and the results come back in order.
        #[test]
        fn par_map_matches_map(items in prop::collection::vec(any::<u16>(), 0..300), threads in 0usize..40) {
            let calls = AtomicUsize::new(0);
            let got = par_map(&items, threads, |&i| {
                calls.fetch_add(1, Ordering::Relaxed);
                u32::from(i) + 1
            });
            prop_assert_eq!(calls.load(Ordering::Relaxed), items.len());
            prop_assert_eq!(got, items.iter().map(|&i| u32::from(i) + 1).collect::<Vec<_>>());
        }

        /// Every host address of the block, in order, without the network and
        /// broadcast addresses unless the block is a /31 or /32.
        #[test]
        fn cidr_v4_expansion(net in any::<u32>(), prefix in 12u32..=32) {
            let list = v4s(&expand_token(&format!("{}/{prefix}", Ipv4Addr::from(net))).unwrap().unwrap());
            let size = 1u64 << (32 - prefix);
            let base = net & !((size - 1) as u32);
            let (first, count) = if prefix < 31 { (base + 1, size - 2) } else { (base, size) };
            prop_assert_eq!(list.len() as u64, count);
            prop_assert_eq!(list[0], first);
            prop_assert!(list.windows(2).all(|w| w[1] == w[0] + 1));
            prop_assert!(list.iter().all(|a| ((a ^ base) as u64) < size));
        }

        #[test]
        fn cidr_v6_expansion(net in any::<u128>(), prefix in 108u32..=128) {
            let list = v6s(&expand_token(&format!("{}/{prefix}", Ipv6Addr::from(net))).unwrap().unwrap());
            let size = 1u128 << (128 - prefix);
            let base = net & !(size - 1);
            prop_assert_eq!(list.len() as u128, size);
            prop_assert_eq!(list[0], base);
            prop_assert!(list.windows(2).all(|w| w[1] == w[0] + 1));
        }

        #[test]
        fn big_blocks_are_refused(v4 in any::<u32>(), v6 in any::<u128>(), p4 in 0u32..12, p6 in 0u32..108) {
            for token in [format!("{}/{p4}", Ipv4Addr::from(v4)), format!("{}/{p6}", Ipv6Addr::from(v6))] {
                let err = expand_token(&token).unwrap_err().0;
                prop_assert!(err.starts_with("range too large"), "{}", err);
            }
        }

        #[test]
        fn v4_range_expansion(start in any::<u32>(), len in 0u32..5000) {
            let end = start.saturating_add(len);
            let (s, e) = (Ipv4Addr::from(start), Ipv4Addr::from(end));
            let list = v4s(&expand_token(&format!("{s}-{e}")).unwrap().unwrap());
            prop_assert_eq!(list.len() as u64, (end - start) as u64 + 1);
            prop_assert_eq!(list[0], start);
            prop_assert_eq!(*list.last().unwrap(), end);
            prop_assert!(list.windows(2).all(|w| w[1] == w[0] + 1));
            // -g with a start and an end gives the same list.
            let g = generate(&[s.to_string(), e.to_string()]).unwrap();
            prop_assert_eq!(v4s(&g), list);
            if end > start {
                let err = expand_token(&format!("{e}-{s}")).unwrap_err().0;
                prop_assert!(err.starts_with("range start is after end"), "{}", err);
            }
        }

        /// "a.b.c.d-N" ends at a.b.c.N.
        #[test]
        fn v4_range_shorthand(start in any::<u32>(), last in any::<u8>()) {
            let s = Ipv4Addr::from(start);
            let end = (start & !0xff) | last as u32;
            let res = expand_token(&format!("{s}-{last}"));
            if end >= start {
                let list = v4s(&res.unwrap().unwrap());
                prop_assert_eq!(list.len() as u32, end - start + 1);
                prop_assert_eq!(*list.last().unwrap(), end);
            } else {
                prop_assert!(res.is_err());
            }
        }

        #[test]
        fn v6_range_expansion(start in any::<u128>(), len in 0u128..3000) {
            let end = start.saturating_add(len);
            let (s, e) = (Ipv6Addr::from(start), Ipv6Addr::from(end));
            let list = v6s(&expand_token(&format!("{s}-{e}")).unwrap().unwrap());
            prop_assert_eq!(list.len() as u128, end - start + 1);
            prop_assert!(list.windows(2).all(|w| w[1] == w[0] + 1));
            prop_assert_eq!(v6s(&generate(&[s.to_string(), e.to_string()]).unwrap()), list);
        }

        /// Arbitrary text is a host name, a list or an error, never a panic.
        #[test]
        fn expand_token_never_panics(token in "\\PC{0,40}") {
            if let Ok(Some(list)) = expand_token(&token) {
                prop_assert!(!list.is_empty() && list.len() <= MAX_TARGETS);
            }
        }

        #[test]
        fn expand_token_on_address_like_text(token in "[0-9a-f:.]{0,20}[-/][0-9a-f:.]{0,20}") {
            if let Ok(Some(list)) = expand_token(&token) {
                prop_assert!(!list.is_empty() && list.len() <= MAX_TARGETS);
            }
        }

        #[test]
        fn read_list_matches_reference(
            lines in prop::collection::vec(
                prop::collection::vec(prop_oneof![
                    "[a-z0-9.:-]{1,12}",
                    Just("#".to_string()),
                    Just("# note".to_string()),
                    "[ \t\r]{1,3}",
                ], 0..5).prop_map(|parts| parts.concat()),
                0..20,
            )
        ) {
            let text = lines.join("\n");
            prop_assert_eq!(read_list(text.as_bytes(), MAX_TARGETS).unwrap(), reference_words(&text));
        }

        /// Words never hold whitespace or a comment, and never exceed a line.
        #[test]
        fn read_list_never_panics(bytes in prop::collection::vec(any::<u8>(), 0..2000), max in 0usize..50) {
            let list = read_list(&bytes[..], max).unwrap();
            prop_assert!(list.len() <= max + 1);
            for w in list {
                prop_assert!(!w.is_empty() && w.len() <= MAX_LINE * 3);
                prop_assert!(!w.contains('#') && !w.chars().any(char::is_whitespace));
            }
        }
    }
}
