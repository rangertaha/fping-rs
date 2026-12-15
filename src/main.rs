mod arp;
mod cli;
mod engine;
mod icmp;
mod output;
mod signals;
mod targets;

use std::fmt;
use std::io::{self, IsTerminal, Write};
use std::net::IpAddr;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::Parser;

use cli::Cli;
use engine::{Config, Event, Host, Transport};
use output::Counts;
use targets::{Family, MAX_TARGETS, Target};

/// Like println!, but a write error ends the run with exit code 4 instead of
/// a panic. A closed pipe never gets here: SIGPIPE ends the process first.
macro_rules! out {
    ($($arg:tt)*) => {
        $crate::write_line(&mut std::io::stdout().lock(), format_args!($($arg)*), true)
    };
}

/// Like eprintln!, but write errors are ignored: there's nowhere to report them.
macro_rules! errln {
    ($($arg:tt)*) => {
        $crate::write_line(&mut std::io::stderr().lock(), format_args!($($arg)*), false)
    };
}

fn write_line(w: &mut impl Write, args: fmt::Arguments, fatal: bool) {
    let res = w.write_fmt(args).and_then(|_| w.write_all(b"\n"));
    if let Err(e) = res
        && fatal
    {
        let _ = writeln!(io::stderr(), "fping-rs: writing output: {e}");
        std::process::exit(4);
    }
}

/// Bad arguments or target specs. Maps to exit code 3.
#[derive(Debug)]
pub struct UsageError(pub String);

impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UsageError {}

fn main() -> ExitCode {
    // Die quietly when stdout is closed early (`fping-rs ... | head`), like
    // other command line tools, instead of panicking on the failed write.
    // SAFETY: called before any other thread exists.
    unsafe { libc::signal(libc::SIGPIPE, libc::SIG_DFL) };
    let cli = match Cli::try_parse() {
        Ok(c) => c,
        Err(e) => {
            let _ = e.print();
            return if e.use_stderr() {
                ExitCode::from(3)
            } else {
                ExitCode::SUCCESS
            };
        }
    };
    match run(cli) {
        Ok(code) => ExitCode::from(code),
        Err(e) => {
            errln!("fping-rs: {e:#}");
            if e.downcast_ref::<UsageError>().is_some() {
                ExitCode::from(3)
            } else {
                ExitCode::from(4)
            }
        }
    }
}

/// Adds targets to the list, refusing to grow it past the limit, so a lot
/// of large blocks fail before all of them are expanded.
fn add_targets(tokens: &mut Vec<String>, new: Vec<String>) -> Result<(), UsageError> {
    if tokens.len() + new.len() > MAX_TARGETS {
        return Err(UsageError(format!(
            "too many targets (limit is {MAX_TARGETS})"
        )));
    }
    tokens.extend(new);
    Ok(())
}

fn expanded(token: String) -> Result<Vec<String>, UsageError> {
    Ok(match targets::expand_token(&token)? {
        Some(list) => list.iter().map(IpAddr::to_string).collect(),
        None => vec![token],
    })
}

fn collect_targets(cli: &Cli) -> Result<Vec<String>> {
    let mut tokens: Vec<String> = Vec::new();
    if cli.generate {
        let list = targets::generate(&cli.targets)?;
        add_targets(&mut tokens, list.iter().map(IpAddr::to_string).collect())?;
    } else {
        for t in &cli.targets {
            add_targets(&mut tokens, expanded(t.clone())?)?;
        }
    }

    let room = MAX_TARGETS - tokens.len();
    let list = match cli.file.as_deref() {
        Some(path) if path.as_os_str() == "-" => {
            Some(targets::read_list(io::stdin().lock(), room).context("reading stdin")?)
        }
        Some(path) => {
            let shown = path.display();
            let f = std::fs::File::open(path).with_context(|| format!("opening {shown}"))?;
            Some(
                targets::read_list(io::BufReader::new(f), room)
                    .with_context(|| format!("reading {shown}"))?,
            )
        }
        None if cli.targets.is_empty() && !io::stdin().is_terminal() => {
            Some(targets::read_list(io::stdin().lock(), room).context("reading stdin")?)
        }
        None => None,
    };
    // Like fping, a list that turns out to be empty isn't a usage error:
    // there's just nothing to ping.
    let read_list = list.is_some();
    for t in list.into_iter().flatten() {
        add_targets(&mut tokens, expanded(t)?)?;
    }
    if tokens.is_empty() && !read_list {
        return Err(UsageError("no targets given (see --help)".into()).into());
    }
    Ok(tokens)
}

fn run(cli: Cli) -> Result<u8> {
    if cli.version {
        // Same shape as fping's "fping: Version 5.1".
        out!("fping-rs: Version {}", env!("CARGO_PKG_VERSION"));
        return Ok(0);
    }
    if let Some((name, hint)) = cli.unsupported() {
        return Err(UsageError(format!(
            "{name} is not supported: it was added to fping after 5.1{hint}"
        ))
        .into());
    }
    if !(cli.backoff >= 1.0 && cli.backoff <= 5.0) {
        return Err(UsageError("backoff must be between 1.0 and 5.0".into()).into());
    }
    let family = if cli.ipv4 || cli.arp {
        Family::V4
    } else if cli.ipv6 {
        Family::V6
    } else {
        Family::Any
    };

    // Names are looked up in parallel, but kept, and reported, in order.
    let names = collect_targets(&cli)?;
    let resolved = targets::par_map(&names, targets::LOOKUP_THREADS, |name| {
        if cli.all {
            targets::resolve_all(name, family)
        } else {
            targets::resolve(name, family).map(|a| vec![a])
        }
    });
    let resolved: Vec<Target> = names
        .into_iter()
        .zip(resolved)
        .map(|(name, resolved)| Target { name, resolved })
        .collect();

    let mut unknown = Vec::new();
    let mut found = Vec::new();
    for t in resolved {
        match t.resolved {
            Ok(list) => {
                for (addr, scope) in list {
                    found.push((t.name.clone(), addr, scope));
                }
            }
            Err(e) => {
                if !cli.json && !cli.quiet() {
                    errln!("{}: {e}", t.name);
                }
                unknown.push((t.name, e));
            }
        }
    }
    // Reverse lookups for -n and -d run in parallel too.
    let shown = targets::par_map(&found, targets::LOOKUP_THREADS, |(name, addr, scope)| {
        display_name(&cli, name, *addr, *scope)
    });
    let mut hosts: Vec<Host> = found
        .into_iter()
        .zip(shown)
        .map(|((_, addr, scope), shown)| Host::new(shown, addr, scope))
        .collect();

    let cfg = Config {
        count: cli.pings(),
        record_pings: cli.vcount.is_some(),
        report_every: cli.report_every(),
        period: Duration::from_millis(cli.period),
        timeout: Duration::from_millis(cli.timeout_ms()),
        retries: cli.retries,
        backoff: cli.backoff,
        interval: Duration::from_millis(cli.interval),
    };

    let totals = if hosts.is_empty() {
        engine::Totals::default()
    } else if cli.arp {
        let IpAddr::V4(first) = hosts[0].addr else {
            unreachable!("ARP mode resolves IPv4 only")
        };
        let mut t = arp::ArpTransport::open(cli.interface.as_deref(), first)?;
        drop_privileges()?;
        if cli.interface.is_none() {
            let addrs: Vec<_> = hosts
                .iter()
                .filter_map(|h| match h.addr {
                    IpAddr::V4(a) => Some(a),
                    IpAddr::V6(_) => None,
                })
                .collect();
            arp::check_same_subnet(&t.iface, &addrs)?;
        }
        if !cli.json {
            errln!(
                "fping-rs: ARP on {} ({})",
                t.iface.name,
                t.iface.addr.map(|a| a.0.to_string()).unwrap_or_default()
            );
        }
        probe(&cli, &mut t, &mut hosts, &cfg)?
    } else {
        let need_v4 = hosts.iter().any(|h| h.addr.is_ipv4());
        let need_v6 = hosts.iter().any(|h| h.addr.is_ipv6());
        let opts = icmp::Options {
            force_raw: cli.raw,
            payload_len: cli.size as usize,
            interface: cli.interface.clone(),
            src: cli.src,
            ttl: cli.ttl,
            tos: cli.tos,
            dontfrag: cli.dontfrag,
            random: cli.random,
            fwmark: cli.fwmark,
        };
        let mut t = icmp::IcmpTransport::open(need_v4, need_v6, &opts)?;
        drop_privileges()?;
        for note in &t.notes {
            errln!("fping-rs: {note}");
        }
        probe(&cli, &mut t, &mut hosts, &cfg)?
    };

    let counts = Counts {
        targets: hosts.len(),
        alive: hosts.iter().filter(|h| h.alive()).count(),
        unreachable: hosts.iter().filter(|h| !h.alive()).count(),
        unknown: unknown.len(),
    };
    let shown = |h: &Host| (!cli.alive || h.alive()) && (!cli.unreachable || !h.alive());

    if cli.json {
        let mut list: Vec<_> = hosts
            .iter()
            .filter(|h| shown(h))
            .map(output::host_json)
            .collect();
        if !cli.alive {
            list.extend(unknown.iter().map(|(n, e)| output::unknown_json(n, e)));
        }
        let doc = serde_json::json!({
            "format": 1,
            "mode": if cli.arp { "arp" } else { "icmp" },
            "targets": list,
            "summary": output::summary_json(&counts, &totals),
        });
        out!("{}", serde_json::to_string_pretty(&doc)?);
    } else if !hosts.is_empty() {
        // Like fping, no summary at all when no target resolved.
        if cli.pings().is_some() {
            // Like fping, -a and -u don't filter the per-target summary.
            let width = name_width(&hosts);
            if per_ping_lines(&cli) {
                errln!("");
            }
            for h in &hosts {
                if cli.vcount.is_some() {
                    errln!("{}", output::vcount_summary(&h.name, width, h));
                } else {
                    errln!("{}", output::host_summary(&h.name, width, h, outage(&cli)));
                }
            }
        }
        if cli.stats {
            let probe = if cli.arp { "ARP" } else { "ICMP Echo" };
            errln!("\n{}", output::stats(&counts, &totals, probe));
        }
    }

    // Like fping, when no target resolved there's nothing to judge: no -x
    // line, and the exit code says why.
    if let Some(n) = cli.reachable.filter(|_| !hosts.is_empty()) {
        let enough = counts.alive >= n as usize;
        if !cli.json {
            let not = if enough { "Enough" } else { "Not enough" };
            out!(
                "{not} hosts reachable (required: {n}, reachable: {})",
                counts.alive
            );
        }
        // Like fping, this decides the exit code on its own.
        return Ok(if enough { 0 } else { 1 });
    }

    Ok(if counts.unknown > 0 {
        2
    } else if counts.unreachable > 0 || hosts.is_empty() {
        1
    } else {
        0
    })
}

/// Gives up every capability, and the root identity of a setuid install,
/// once the sockets are open: using them needs no privilege.
fn drop_privileges() -> Result<()> {
    #[repr(C)]
    struct CapHeader {
        version: u32,
        pid: libc::c_int,
    }
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct CapData {
        effective: u32,
        permitted: u32,
        inheritable: u32,
    }
    const CAP_VERSION_3: u32 = 0x2008_0522;

    let fail = |what: &str| anyhow::anyhow!("dropping {what}: {}", io::Error::last_os_error());
    // SAFETY: plain id syscalls with no pointers.
    unsafe {
        let gid = libc::getgid();
        if libc::getegid() != gid && libc::setresgid(gid, gid, gid) != 0 {
            return Err(fail("group privileges"));
        }
        let uid = libc::getuid();
        if libc::geteuid() != uid && libc::setresuid(uid, uid, uid) != 0 {
            return Err(fail("user privileges"));
        }
    }
    let mut header = CapHeader {
        version: CAP_VERSION_3,
        pid: 0,
    };
    let data = [CapData::default(); 2];
    // SAFETY: header and data are valid capset(2) arguments for version 3.
    let rc = unsafe { libc::syscall(libc::SYS_capset, &mut header, data.as_ptr()) };
    if rc != 0 {
        return Err(fail("capabilities"));
    }
    Ok(())
}

// "Network is unreachable (os error 101)" -> "Network is unreachable"
fn strip_os_error(msg: &str) -> &str {
    match msg.rfind(" (os error ") {
        Some(i) if msg.ends_with(')') => &msg[..i],
        _ => msg,
    }
}

/// The name a target is shown by: as given, its address (-A), its reverse
/// DNS name (-n for address targets, -d for all), or the name and address
/// (-A with -n or -d), like fping.
fn display_name(cli: &Cli, given: &str, addr: IpAddr, scope: u32) -> String {
    let lookup = cli.rdns || (cli.name && given.parse::<IpAddr>().is_ok());
    let name = if lookup {
        targets::reverse(addr, scope).unwrap_or_else(|| given.to_string())
    } else {
        given.to_string()
    };
    match (cli.addr, cli.name || cli.rdns) {
        (true, true) => format!("{name} ({addr})"),
        (true, false) => addr.to_string(),
        (false, _) => name,
    }
}

/// -q, -Q and -x hide the per-target lines in the default mode, apart
/// from the -a and -u lists.
fn hide_results(cli: &Cli) -> bool {
    cli.quiet() || cli.reachable.is_some()
}

/// Count mode prints a line per reply or timeout unless -q, -Q, -x, -a or
/// -u is given, like fping. Loop mode ignores -a and -u, like fping.
fn per_ping_lines(cli: &Cli) -> bool {
    !hide_results(cli) && (cli.loop_mode || (!cli.alive && !cli.unreachable))
}

/// The period to work out -o's outage time with, if -o is given.
fn outage(cli: &Cli) -> Option<u64> {
    cli.outage.then_some(cli.period)
}

/// -D's timestamp in front of a per-ping line.
fn stamp(cli: &Cli) -> String {
    if cli.timestamp {
        output::timestamp(std::time::SystemTime::now()) + " "
    } else {
        String::new()
    }
}

fn name_width(hosts: &[Host]) -> usize {
    hosts.iter().map(|h| h.name.len()).max().unwrap_or(0)
}

fn probe<T: Transport>(
    cli: &Cli,
    t: &mut T,
    hosts: &mut [Host],
    cfg: &Config,
) -> Result<engine::Totals> {
    let width = name_width(hosts);
    let text = !cli.json;
    let mut first_report = true;
    signals::install().context("catching signals")?;
    let totals = engine::run(
        t,
        hosts,
        cfg,
        &signals::RECEIVED,
        |h, ev| {
            if !text {
                return;
            }
            match ev {
                // -q hides the "is alive" lines but not the -a list, like fping.
                Event::Alive { rtt } if !cli.unreachable && (cli.alive || !hide_results(cli)) => {
                    let rtt = cli.elapsed.then_some(rtt);
                    let bare = cli.alive;
                    out!("{}", output::alive_line(&h.name, bare, h.mac.as_ref(), rtt));
                }
                // Unreachable hosts are listed at the end, see below.
                Event::Reply { ping, bytes, rtt } if per_ping_lines(cli) => {
                    out!(
                        "{}{}",
                        stamp(cli),
                        output::reply_line(&h.name, width, ping, bytes, rtt, h)
                    );
                }
                Event::Timeout { ping } if per_ping_lines(cli) => {
                    out!(
                        "{}{}",
                        stamp(cli),
                        output::timeout_line(&h.name, width, ping, h)
                    );
                }
                // Like fping, only the default output mode shows send errors.
                Event::SendError { error } if per_ping_lines(cli) && cli.pings().is_none() => {
                    errln!(
                        "{}: error while sending ping: {}",
                        h.name,
                        strip_os_error(&error)
                    )
                }
                // Every mode but -q and -Q shows them, like fping.
                Event::IcmpError(e) if !cli.quiet() => {
                    errln!("{}", output::icmp_error_line(&e, &h.name))
                }
                // fping shows these only when it isn't printing a line per
                // reply, and in loop mode counts them as replies. fping-rs
                // always shows them and never counts them as replies.
                Event::Duplicate { ping, bytes, rtt } => {
                    errln!("{}", output::duplicate_line(&h.name, ping, bytes, rtt))
                }
                _ => {}
            }
        },
        |hosts, quit| {
            // SIGQUIT or -Q: counts since the last report, like fping. -N
            // changes the -Q reports only.
            if text && cli.netdata && cli.squiet.is_some() && !quit {
                let every = cli.squiet.unwrap_or(0.0) as u64;
                for h in hosts {
                    out!(
                        "{}",
                        output::netdata(&h.name, &h.split, first_report, every)
                    );
                }
                first_report = false;
                return;
            }
            if text && per_ping_lines(cli) {
                errln!("");
            }
            errln!("[{}]", output::clock(output::now()));
            for h in hosts {
                errln!(
                    "{}",
                    output::split_summary(&h.name, width, &h.split, outage(cli))
                );
            }
        },
    );
    signals::restore();
    let totals = totals.context("waiting for replies")?;
    // Like fping, the unreachable hosts are listed when all is done, in
    // the order they were given, after the alive ones.
    if text && cfg.count.is_none() {
        for h in hosts.iter().filter(|h| !h.alive()) {
            if cli.unreachable {
                out!("{}", h.name);
            } else if !cli.alive && !hide_results(cli) {
                out!("{}", output::unreachable_line(&h.name));
            }
        }
    }
    Ok(totals)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn per_ping_lines_like_fping() {
        let lines = |args: &[&str]| {
            let mut argv = vec!["fping-rs"];
            argv.extend_from_slice(args);
            argv.push("127.0.0.1");
            per_ping_lines(&Cli::try_parse_from(argv).unwrap())
        };
        assert!(lines(&["-c", "1"]));
        assert!(!lines(&["-c", "1", "-a"]));
        assert!(!lines(&["-C", "1", "-u"]));
        assert!(!lines(&["-c", "1", "-q"]));
        assert!(lines(&["-l"]));
        assert!(lines(&["-l", "-a"]));
        assert!(lines(&["-l", "-u"]));
        assert!(!lines(&["-l", "-q"]));
        assert!(!lines(&["-l", "-x", "1"]));
        assert!(!lines(&["-l", "-Q", "1"]));
    }

    #[test]
    fn os_error_suffix_is_stripped() {
        assert_eq!(
            strip_os_error("Network is unreachable (os error 101)"),
            "Network is unreachable"
        );
        assert_eq!(
            strip_os_error("no socket for this address family"),
            "no socket for this address family"
        );
        assert_eq!(
            strip_os_error("odd (os error 1) tail"),
            "odd (os error 1) tail"
        );
    }

    #[test]
    fn stderr_write_errors_are_ignored() {
        struct Full;
        impl Write for Full {
            fn write(&mut self, _: &[u8]) -> io::Result<usize> {
                Err(io::Error::from_raw_os_error(libc::ENOSPC))
            }
            fn flush(&mut self) -> io::Result<()> {
                Ok(())
            }
        }
        // Not fatal: returns instead of exiting the test process.
        write_line(&mut Full, format_args!("x"), false);
        let mut buf = Vec::new();
        write_line(&mut buf, format_args!("a {}", 1), true);
        assert_eq!(buf, b"a 1\n");
    }
}
