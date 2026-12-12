mod arp;
mod engine;
mod icmp;
mod output;
mod targets;

use std::fmt;
use std::io::{self, IsTerminal};
use std::net::IpAddr;
use std::process::ExitCode;
use std::time::Duration;

use anyhow::{Context, Result};
use clap::Parser;

use engine::{Config, Event, Host, Transport};
use output::Counts;
use targets::{Family, Target};

/// Bad arguments or target specs. Maps to exit code 3.
#[derive(Debug)]
pub struct UsageError(pub String);

impl fmt::Display for UsageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for UsageError {}

#[derive(Parser, Debug)]
#[command(
    name = "fping-rs",
    version,
    about = "Ping many hosts in parallel with ICMP echo or ARP",
    after_help = "Exit status: 0 all alive, 1 some unreachable, 2 address not found, \
                  3 invalid arguments, 4 system error."
)]
struct Cli {
    /// Hosts, addresses, CIDR blocks (10.0.0.0/24) or ranges (10.0.0.1-10.0.0.9, 10.0.0.1-9)
    targets: Vec<String>,

    /// Generate targets from a CIDR block, a range, or a start and end address
    #[arg(short = 'g', long)]
    generate: bool,

    /// Read targets from a file, one per line ("-" for stdin)
    #[arg(short = 'f', long, value_name = "FILE")]
    file: Option<String>,

    /// Send this many pings to each target and print per-ping results
    #[arg(short = 'c', long, value_parser = clap::value_parser!(u32).range(1..))]
    count: Option<u32>,

    /// Time between pings to the same target, in ms
    #[arg(short = 'p', long, value_name = "MS", default_value_t = 1000,
          value_parser = clap::value_parser!(u64).range(1..))]
    period: u64,

    /// Time to wait for a reply, in ms
    #[arg(short = 't', long, value_name = "MS", default_value_t = 500,
          value_parser = clap::value_parser!(u64).range(1..))]
    timeout: u64,

    /// Retries per target when not using -c
    #[arg(short = 'r', long, default_value_t = 3)]
    retries: u32,

    /// Multiply the timeout by this after each retry
    #[arg(short = 'B', long, default_value_t = 1.5)]
    backoff: f64,

    /// Minimum time between any two packets sent, in ms
    #[arg(short = 'i', long, value_name = "MS", default_value_t = 10)]
    interval: u64,

    /// ICMP payload size in bytes
    #[arg(short = 'b', long, value_name = "BYTES", default_value_t = 56,
          value_parser = clap::value_parser!(u16).range(0..=65000))]
    size: u16,

    /// Show only alive targets
    #[arg(short = 'a', long, conflicts_with = "unreachable")]
    alive: bool,

    /// Show only unreachable targets
    #[arg(short = 'u', long)]
    unreachable: bool,

    /// Print summary statistics to stderr when done
    #[arg(short = 's', long)]
    stats: bool,

    /// Show the round trip time of the reply that marked a target alive
    #[arg(short = 'e', long)]
    elapsed: bool,

    /// Don't print per-ping results in -c mode
    #[arg(short = 'q', long)]
    quiet: bool,

    /// Show addresses instead of the names given
    #[arg(short = 'A', long)]
    addr: bool,

    /// Use IPv4 only
    #[arg(short = '4', long, conflicts_with = "ipv6")]
    ipv4: bool,

    /// Use IPv6 only
    #[arg(short = '6', long)]
    ipv6: bool,

    /// Print results as JSON on stdout when done
    #[arg(long)]
    json: bool,

    /// Send ARP requests instead of ICMP (IPv4, local subnet, needs CAP_NET_RAW)
    #[arg(long, conflicts_with_all = ["ipv6", "raw"])]
    arp: bool,

    /// Interface for ARP mode
    #[arg(short = 'I', long, value_name = "IFACE", requires = "arp")]
    interface: Option<String>,

    /// Use raw ICMP sockets even if unprivileged ones are allowed
    #[arg(long)]
    raw: bool,
}

fn main() -> ExitCode {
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
            eprintln!("fping-rs: {e:#}");
            if e.downcast_ref::<UsageError>().is_some() {
                ExitCode::from(3)
            } else {
                ExitCode::from(4)
            }
        }
    }
}

fn collect_targets(cli: &Cli) -> Result<Vec<String>> {
    let mut tokens: Vec<String> = Vec::new();
    if cli.generate {
        tokens.extend(
            targets::generate(&cli.targets)?
                .iter()
                .map(IpAddr::to_string),
        );
    } else {
        for t in &cli.targets {
            match targets::expand_token(t)? {
                Some(list) => tokens.extend(list.iter().map(IpAddr::to_string)),
                None => tokens.push(t.clone()),
            }
        }
    }

    let list = match cli.file.as_deref() {
        Some("-") => Some(targets::read_list(io::stdin().lock()).context("reading stdin")?),
        Some(path) => {
            let f = std::fs::File::open(path).with_context(|| format!("opening {path}"))?;
            Some(
                targets::read_list(io::BufReader::new(f))
                    .with_context(|| format!("reading {path}"))?,
            )
        }
        None if cli.targets.is_empty() && !io::stdin().is_terminal() => {
            Some(targets::read_list(io::stdin().lock()).context("reading stdin")?)
        }
        None => None,
    };
    for t in list.into_iter().flatten() {
        match targets::expand_token(&t)? {
            Some(l) => tokens.extend(l.iter().map(IpAddr::to_string)),
            None => tokens.push(t),
        }
    }
    if tokens.is_empty() {
        return Err(UsageError("no targets given (see --help)".into()).into());
    }
    if tokens.len() as u128 > targets::MAX_TARGETS {
        return Err(UsageError(format!(
            "too many targets (limit is {})",
            targets::MAX_TARGETS
        ))
        .into());
    }
    Ok(tokens)
}

fn run(cli: Cli) -> Result<u8> {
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

    let resolved: Vec<Target> = collect_targets(&cli)?
        .into_iter()
        .map(|name| {
            let resolved = targets::resolve(&name, family);
            Target { name, resolved }
        })
        .collect();

    let mut unknown = Vec::new();
    let mut hosts = Vec::new();
    for t in resolved {
        match t.resolved {
            Ok((addr, scope)) => {
                let name = if cli.addr { addr.to_string() } else { t.name };
                hosts.push(Host::new(name, addr, scope));
            }
            Err(e) => {
                if !cli.json {
                    eprintln!("{}: {e}", t.name);
                }
                unknown.push((t.name, e));
            }
        }
    }

    let cfg = Config {
        count: cli.count,
        period: Duration::from_millis(cli.period),
        timeout: Duration::from_millis(cli.timeout),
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
        if !cli.json {
            eprintln!(
                "fping-rs: ARP on {} ({})",
                t.iface.name,
                t.iface.addr.map(|a| a.0.to_string()).unwrap_or_default()
            );
        }
        probe(&cli, &mut t, &mut hosts, &cfg)?
    } else {
        let need_v4 = hosts.iter().any(|h| h.addr.is_ipv4());
        let need_v6 = hosts.iter().any(|h| h.addr.is_ipv6());
        let mut t = icmp::IcmpTransport::open(need_v4, need_v6, cli.raw, cli.size as usize)?;
        for note in &t.notes {
            eprintln!("fping-rs: {note}");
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
            "mode": if cli.arp { "arp" } else { "icmp" },
            "targets": list,
            "summary": output::summary_json(&counts, &totals),
        });
        println!("{}", serde_json::to_string_pretty(&doc)?);
    } else {
        if cli.count.is_some() {
            let width = name_width(&hosts);
            if !cli.quiet {
                eprintln!();
            }
            for h in hosts.iter().filter(|h| shown(h)) {
                eprintln!("{}", output::host_summary(&h.name, width, h));
            }
        }
        if cli.stats {
            let probe = if cli.arp { "ARP" } else { "ICMP Echo" };
            eprintln!("\n{}", output::stats(&counts, &totals, probe));
        }
    }

    Ok(if counts.unknown > 0 {
        2
    } else if counts.unreachable > 0 {
        1
    } else {
        0
    })
}

// "Network is unreachable (os error 101)" -> "Network is unreachable"
fn strip_os_error(msg: &str) -> &str {
    match msg.rfind(" (os error ") {
        Some(i) if msg.ends_with(')') => &msg[..i],
        _ => msg,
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
    let totals = engine::run(t, hosts, cfg, |h, ev| {
        if !text {
            return;
        }
        match ev {
            Event::Alive { rtt } if !cli.unreachable => {
                let rtt = cli.elapsed.then_some(rtt);
                let bare = cli.alive;
                println!("{}", output::alive_line(&h.name, bare, h.mac.as_ref(), rtt));
            }
            Event::Unreachable if cli.unreachable => println!("{}", h.name),
            Event::Unreachable if !cli.alive => {
                println!("{}", output::unreachable_line(&h.name));
            }
            Event::Reply { ping, bytes, rtt } if !cli.quiet => {
                println!(
                    "{}",
                    output::reply_line(&h.name, width, ping, bytes, rtt, h)
                );
            }
            Event::SendError { error } => {
                eprintln!(
                    "{}: error while sending: {}",
                    h.name,
                    strip_os_error(&error)
                )
            }
            _ => {}
        }
    })
    .context("waiting for replies")?;
    Ok(totals)
}
