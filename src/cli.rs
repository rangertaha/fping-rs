// Kept free of crate-internal imports so examples/gen_assets.rs can include it.

use clap::Parser;

#[derive(Parser, Debug)]
#[command(
    name = "fping-rs",
    version,
    disable_version_flag = true,
    args_override_self = true,
    about = "Ping many hosts in parallel with ICMP echo or ARP",
    after_help = "Exit status: 0 all alive, 1 some unreachable, 2 address not found, \
                  3 invalid arguments, 4 system error. With -x: 0 if enough targets are \
                  alive, 1 if not.\n\n\
                  For fping compatibility, --retry, --unreach and --iface are the same as \
                  --retries, --unreachable and --interface, -V is the same as -v, -T N is \
                  accepted and ignored, and so is --check-source (replies from other addresses \
                  are always ignored)."
)]
pub struct Cli {
    /// Hosts, addresses, CIDR blocks (10.0.0.0/24) or ranges (10.0.0.1-10.0.0.9, 10.0.0.1-9)
    pub targets: Vec<String>,

    /// Generate targets from a CIDR block, a range, or a start and end address
    #[arg(short = 'g', long)]
    pub generate: bool,

    /// Read targets from a file, one per line ("-" for stdin)
    #[arg(short = 'f', long, value_name = "FILE")]
    pub file: Option<std::path::PathBuf>,

    /// Send this many pings to each target and print per-ping results
    #[arg(short = 'c', long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub count: Option<u32>,

    /// Like -c, and print each target's round trip times on one line at the end
    #[arg(short = 'C', long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub vcount: Option<u32>,

    /// Loop mode: ping until interrupted, then print the summary
    #[arg(short = 'l', long = "loop", conflicts_with_all = ["count", "vcount"])]
    pub loop_mode: bool,

    /// Time between pings to the same target, in ms
    #[arg(short = 'p', long, value_name = "MS", default_value_t = 1000,
          value_parser = clap::value_parser!(u64).range(1..))]
    pub period: u64,

    /// Time to wait for a reply, in ms [default: 500, or with -c, -C or -l the -p period up to 2000]
    #[arg(short = 't', long, value_name = "MS",
          value_parser = clap::value_parser!(u64).range(1..))]
    pub timeout: Option<u64>,

    /// Retries per target in the default mode (not -c, -C or -l)
    #[arg(
        short = 'r',
        long,
        visible_alias = "retry",
        value_name = "N",
        default_value_t = 3
    )]
    pub retries: u32,

    /// Multiply the timeout by this after each retry
    #[arg(short = 'B', long, value_name = "N", default_value_t = 1.5)]
    pub backoff: f64,

    /// Minimum time between any two packets sent, in ms
    #[arg(short = 'i', long, value_name = "MS", default_value_t = 10)]
    pub interval: u64,

    /// ICMP payload size in bytes
    #[arg(short = 'b', long, value_name = "BYTES", default_value_t = 56,
          value_parser = clap::value_parser!(u16).range(0..=65000))]
    pub size: u16,

    /// Show only alive targets
    #[arg(short = 'a', long, conflicts_with = "unreachable")]
    pub alive: bool,

    /// Show only unreachable targets
    #[arg(short = 'u', long, visible_alias = "unreach")]
    pub unreachable: bool,

    /// Print summary statistics to stderr when done
    #[arg(short = 's', long)]
    pub stats: bool,

    /// Show the round trip time of the reply that marked a target alive
    #[arg(short = 'e', long)]
    pub elapsed: bool,

    /// Quiet: don't print per-target or per-ping results and errors, only -a/-u lists and summaries
    #[arg(short = 'q', long)]
    pub quiet: bool,

    /// Like -q, and print the interim counts every SECS seconds in count and loop modes
    #[arg(short = 'Q', long, value_name = "SECS", value_parser = parse_secs)]
    pub squiet: Option<f64>,

    /// With -Q, print the interim counts on stdout in netdata's format
    #[arg(short = 'N', long)]
    pub netdata: bool,

    /// Show the outage time (lost pings times the -p period) in the summaries
    #[arg(short = 'o', long)]
    pub outage: bool,

    /// Print a Unix timestamp before each per-ping line
    #[arg(short = 'D', long)]
    pub timestamp: bool,

    /// Say whether at least N targets are alive, and exit 0 if so, 1 if not
    #[arg(short = 'x', long, value_name = "N", value_parser = clap::value_parser!(u32).range(1..))]
    pub reachable: Option<u32>,

    /// Show the names of address targets (reverse DNS)
    #[arg(short = 'n', long, conflicts_with = "rdns")]
    pub name: bool,

    /// Show every target by its reverse DNS name, even ones given as names
    #[arg(short = 'd', long)]
    pub rdns: bool,

    /// Ping every address of each name, not just the first
    #[arg(short = 'm', long)]
    pub all: bool,

    /// Show addresses instead of the names given (with -n or -d, both)
    #[arg(short = 'A', long)]
    pub addr: bool,

    /// Use IPv4 only
    #[arg(short = '4', long, conflicts_with = "ipv6")]
    pub ipv4: bool,

    /// Use IPv6 only
    #[arg(short = '6', long)]
    pub ipv6: bool,

    /// Print results as JSON on stdout when done
    #[arg(long)]
    pub json: bool,

    /// Send ARP requests instead of ICMP (IPv4, local subnet, needs CAP_NET_RAW)
    #[arg(long, conflicts_with_all = ["ipv6", "raw"])]
    pub arp: bool,

    /// Bind to this interface (in ARP mode, send ARP requests on it)
    #[arg(short = 'I', long, visible_alias = "iface", value_name = "IFACE")]
    pub interface: Option<String>,

    /// Set the source address
    #[arg(short = 'S', long = "src", value_name = "IP", conflicts_with = "arp")]
    pub src: Option<std::net::IpAddr>,

    /// Set the IP TTL (IPv6 hop limit)
    #[arg(short = 'H', long, value_name = "N", conflicts_with = "arp",
          value_parser = clap::value_parser!(u8).range(1..))]
    pub ttl: Option<u8>,

    /// Set the type of service (IPv6 traffic class), decimal or 0x hex
    #[arg(short = 'O', long, value_name = "N", conflicts_with = "arp", value_parser = parse_tos)]
    pub tos: Option<u8>,

    /// Set the Don't Fragment bit
    #[arg(short = 'M', long, conflicts_with = "arp")]
    pub dontfrag: bool,

    /// Fill the ICMP payload with random bytes
    #[arg(short = 'R', long, conflicts_with = "arp")]
    pub random: bool,

    /// Set the firewall mark on sent packets (needs CAP_NET_ADMIN)
    #[arg(short = 'k', long, value_name = "MARK", conflicts_with = "arp")]
    pub fwmark: Option<u32>,

    /// Use raw ICMP sockets even if unprivileged ones are allowed
    #[arg(long)]
    pub raw: bool,

    /// Ignored, for compatibility with fping 2.4
    #[arg(short = 'T', value_name = "N", hide = true)]
    pub ignored_t: Option<String>,

    /// Print the version
    #[arg(short = 'v', long, short_alias = 'V')]
    pub version: bool,

    /// Ignored: replies from other addresses than the target's are always ignored
    #[arg(long, hide = true)]
    pub check_source: bool,

    // Options added after fping 5.1. They are refused with a clear error.
    #[arg(long, hide = true)]
    pub print_ttl: bool,
    #[arg(long, hide = true)]
    pub print_tos: bool,
    #[arg(long, hide = true)]
    pub icmp_timestamp: bool,
    #[arg(long, hide = true, value_name = "MS")]
    pub seqmap_timeout: Option<String>,
    #[arg(short = 'X', long, hide = true, value_name = "N")]
    pub fast_reachable: Option<String>,
    #[arg(long, hide = true, value_name = "FORMAT")]
    pub timestamp_format: Option<String>,
    #[arg(short = 'J', hide = true)]
    pub fping_json: bool,
}

/// A TOS byte in decimal or 0x hex, like fping takes it.
fn parse_tos(s: &str) -> Result<u8, String> {
    let v = match s.strip_prefix("0x").or_else(|| s.strip_prefix("0X")) {
        Some(hex) => u32::from_str_radix(hex, 16),
        None => s.parse::<u32>(),
    }
    .map_err(|_| format!("'{s}' is not a number"))?;
    u8::try_from(v).map_err(|_| format!("{s} is out of range (0-255)"))
}

/// Seconds for -Q: a number from 0 up to about 136 years.
fn parse_secs(s: &str) -> Result<f64, String> {
    match s.parse::<f64>() {
        Ok(v) if (0.0..=u32::MAX as f64).contains(&v) => Ok(v),
        _ => Err(format!("'{s}' is not a number of seconds")),
    }
}

impl Cli {
    /// The first option given that fping-rs knows from newer fping
    /// versions but doesn't support, with a hint.
    pub fn unsupported(&self) -> Option<(&'static str, &'static str)> {
        [
            (self.print_ttl, "--print-ttl", ""),
            (self.print_tos, "--print-tos", ""),
            (self.icmp_timestamp, "--icmp-timestamp", ""),
            (self.seqmap_timeout.is_some(), "--seqmap-timeout", ""),
            (
                self.fast_reachable.is_some(),
                "-X/--fast-reachable",
                " (use -x)",
            ),
            (
                self.timestamp_format.is_some(),
                "--timestamp-format",
                " (-D prints Unix time)",
            ),
            (
                self.fping_json,
                "-J",
                " (--json prints fping-rs's own JSON format)",
            ),
        ]
        .into_iter()
        .find(|o| o.0)
        .map(|(_, name, hint)| (name, hint))
    }

    /// -q, or -Q which implies it: no per-target or per-ping lines and no
    /// resolver errors.
    pub fn quiet(&self) -> bool {
        self.quiet || self.squiet.is_some()
    }

    /// How often -Q prints the interim counts. Only in count and loop
    /// modes, like fping, and never for -Q 0.
    pub fn report_every(&self) -> Option<std::time::Duration> {
        self.squiet
            .filter(|s| *s > 0.0 && self.pings().is_some())
            .map(std::time::Duration::from_secs_f64)
    }

    /// Pings per target in count mode (-c, -C), or as good as forever with
    /// -l. None in the default mode, which stops at the first reply.
    pub fn pings(&self) -> Option<u32> {
        if self.loop_mode {
            Some(u32::MAX)
        } else {
            self.vcount.or(self.count)
        }
    }

    /// The -t value, or fping's default: 500 ms, or in count mode the -p
    /// period up to 2000 ms.
    pub fn timeout_ms(&self) -> u64 {
        match (self.timeout, self.pings()) {
            (Some(t), _) => t,
            (None, Some(_)) => self.period.min(2000),
            (None, None) => 500,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn timeout(args: &[&str]) -> u64 {
        let mut argv = vec!["fping-rs"];
        argv.extend_from_slice(args);
        Cli::try_parse_from(argv).unwrap().timeout_ms()
    }

    #[test]
    fn interim_reports() {
        let every = |args: &[&str]| {
            let mut argv = vec!["fping-rs"];
            argv.extend_from_slice(args);
            Cli::try_parse_from(argv).unwrap().report_every()
        };
        let ms = std::time::Duration::from_millis;
        assert_eq!(every(&["-Q", "2", "-c", "3", "x"]), Some(ms(2000)));
        assert_eq!(every(&["-Q", "0.5", "-l", "x"]), Some(ms(500)));
        assert_eq!(every(&["-Q", "0", "-l", "x"]), None);
        assert_eq!(every(&["-Q", "2", "x"]), None);
        assert_eq!(every(&["-c", "2", "x"]), None);
        assert!(parse_secs("-1").is_err());
        assert!(parse_secs("NaN").is_err());
        assert!(parse_secs("1e10").is_err());
        assert_eq!(parse_secs("1e3"), Ok(1000.0));
    }

    #[test]
    fn repeated_options_last_wins() {
        let parse = |args: &[&str]| {
            let mut argv = vec!["fping-rs"];
            argv.extend_from_slice(args);
            Cli::try_parse_from(argv).unwrap()
        };
        let cli = parse(&["-c", "1", "-c", "3", "-t", "30", "-t", "40", "a", "b"]);
        assert_eq!((cli.count, cli.timeout), (Some(3), Some(40)));
        assert_eq!(cli.targets, ["a", "b"]);
        let cli = parse(&[
            "-q", "-q", "-a", "-a", "-s", "-s", "-x", "1", "-x", "2", "a",
        ]);
        assert!(cli.quiet && cli.alive && cli.stats);
        assert_eq!(cli.reachable, Some(2));
        assert_eq!(parse(&["a", "-c", "1", "b"]).targets, ["a", "b"]);
        // Options that can't go together still can't.
        assert!(Cli::try_parse_from(["fping-rs", "-l", "-c", "1", "a"]).is_err());
        assert!(Cli::try_parse_from(["fping-rs", "-a", "-u", "a"]).is_err());
    }

    #[test]
    fn tos_decimal_or_hex() {
        assert_eq!(parse_tos("16"), Ok(16));
        assert_eq!(parse_tos("0x10"), Ok(16));
        assert_eq!(parse_tos("0XfF"), Ok(255));
        assert_eq!(parse_tos("0"), Ok(0));
        assert!(parse_tos("256").unwrap_err().contains("out of range"));
        assert!(parse_tos("0x100").is_err());
        assert!(parse_tos("zz").unwrap_err().contains("not a number"));
        assert!(parse_tos("0x").is_err());
        assert!(parse_tos("-1").is_err());
    }

    #[test]
    fn count_mode_timeout_follows_period() {
        assert_eq!(timeout(&["127.0.0.1"]), 500);
        assert_eq!(timeout(&["-p", "100", "127.0.0.1"]), 500);
        assert_eq!(timeout(&["-c", "3", "127.0.0.1"]), 1000);
        assert_eq!(timeout(&["-c", "3", "-p", "300", "127.0.0.1"]), 300);
        assert_eq!(timeout(&["-c", "3", "-p", "5000", "127.0.0.1"]), 2000);
        assert_eq!(timeout(&["-c", "3", "-t", "700", "127.0.0.1"]), 700);
        assert_eq!(timeout(&["-t", "50", "127.0.0.1"]), 50);
        assert_eq!(timeout(&["-l", "127.0.0.1"]), 1000);
        assert_eq!(timeout(&["-l", "-p", "3000", "127.0.0.1"]), 2000);
        assert_eq!(timeout(&["-C", "2", "-p", "300", "127.0.0.1"]), 300);
    }
}
