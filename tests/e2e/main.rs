// End to end tests against the built binary.
//
// Loopback targets run in the normal network namespace. TEST-NET-1 targets
// (192.0.2.0/24) run inside a throwaway namespace (unshare -rn) where that
// block is routed to a dummy interface, so the packets are dropped on this
// host and never reach a real network. Those tests are skipped when
// unprivileged user namespaces are not available.

use std::process::{Command, Output, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_fping-rs");

const NETNS_SETUP: &str = "ip link set lo up && \
    ip link add d0 type dummy && ip link set d0 up && \
    ip route add 192.0.2.0/24 dev d0 && exec \"$@\"";

fn run(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// Runs the binary in an isolated namespace. None if that isn't possible here.
fn run_isolated(args: &[&str]) -> Option<Output> {
    let mut cmd = Command::new("unshare");
    cmd.args(["-rn", "sh", "-c", NETNS_SETUP, "sh", BIN])
        .args(args)
        .stdin(Stdio::null());
    let probe = Command::new("unshare")
        .args(["-rn", "sh", "-c", NETNS_SETUP, "sh", "true"])
        .output()
        .ok()?;
    if !probe.status.success() {
        eprintln!("skipping: cannot create an isolated network namespace");
        return None;
    }
    Some(cmd.output().unwrap())
}

fn out(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn err(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn icmp_ok() -> bool {
    let o = run(&["-r", "0", "127.0.0.1"]);
    if o.status.code() == Some(4) {
        eprintln!("skipping: no ICMP socket available: {}", err(&o));
        return false;
    }
    true
}

/// Replaces every number with N so timing values don't matter.
fn shape(s: &str) -> String {
    let mut res = String::new();
    let mut in_num = false;
    for c in s.chars() {
        if c.is_ascii_digit() || (in_num && c == '.') {
            if !in_num {
                res.push('N');
                in_num = true;
            }
        } else {
            in_num = false;
            res.push(c);
        }
    }
    res
}

#[test]
fn default_mode_loopback() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["127.0.0.1", "::1", "localhost"]);
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    assert_eq!(
        out(&o),
        "127.0.0.1 is alive\n::1 is alive\nlocalhost is alive\n"
    );
    assert_eq!(err(&o), "");
}

#[test]
fn elapsed_format() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["-e", "127.0.0.1"]);
    assert_eq!(shape(&out(&o)), "N is alive (N ms)\n");
}

#[test]
fn count_mode_format() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["-c", "2", "-p", "50", "127.0.0.1", "::1"]);
    assert_eq!(o.status.code(), Some(0));
    let lines: Vec<String> = out(&o).lines().map(shape).collect();
    assert_eq!(lines.len(), 4);
    assert!(lines.contains(&"N : [N], N bytes, N ms (N avg, N% loss)".to_string()));
    assert!(lines.contains(&"::N       : [N], N bytes, N ms (N avg, N% loss)".to_string()));
    assert_eq!(
        shape(&err(&o)),
        "\nN : xmt/rcv/%loss = N/N/N%, min/avg/max = N/N/N\n\
         ::N       : xmt/rcv/%loss = N/N/N%, min/avg/max = N/N/N\n"
    );
    assert!(err(&o).contains("= 2/2/0%"));
}

#[test]
fn summary_block() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["-s", "127.0.0.1", "::1"]);
    let expect = "
       N targets
       N alive
       N unreachable
       N unknown addresses

       N timeouts (waiting for response)
       N ICMP Echo requests sent
       N ICMP Echo replies received

   N ms (min round trip time)
   N ms (avg round trip time)
   N ms (max round trip time)
   N sec (elapsed real time)
";
    assert_eq!(shape(&err(&o)), expect);
    assert!(err(&o).contains("       2 alive\n"));
}

#[test]
fn not_found_beats_alive() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["127.0.0.1", "-4", "::1"]);
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(out(&o), "127.0.0.1 is alive\n");
}

#[test]
fn testnet_unreachable() {
    let Some(o) = run_isolated(&["-t", "50", "-r", "1", "127.0.0.1", "192.0.2.1"]) else {
        return;
    };
    assert_eq!(o.status.code(), Some(1), "{}", err(&o));
    assert_eq!(out(&o), "127.0.0.1 is alive\n192.0.2.1 is unreachable\n");
}

#[test]
fn testnet_filters() {
    let args = ["-t", "50", "-r", "0", "127.0.0.1", "192.0.2.1", "192.0.2.2"];
    let Some(o) = run_isolated(&[&["-u"], &args[..]].concat()) else {
        return;
    };
    assert_eq!(out(&o), "192.0.2.1\n192.0.2.2\n");
    let o = run_isolated(&[&["-a"], &args[..]].concat()).unwrap();
    assert_eq!(out(&o), "127.0.0.1\n");
    assert_eq!(o.status.code(), Some(1));
}

#[test]
fn testnet_count_mode_loss() {
    let Some(o) = run_isolated(&["-c", "2", "-p", "50", "-t", "50", "127.0.0.1", "192.0.2.1"])
    else {
        return;
    };
    assert_eq!(o.status.code(), Some(1));
    let stdout = out(&o);
    assert_eq!(stdout.lines().count(), 4, "{stdout}");
    assert!(
        stdout.contains("192.0.2.1 : [0], timed out (NaN avg, 100% loss)\n"),
        "{stdout}"
    );
    assert!(
        stdout.contains("192.0.2.1 : [1], timed out (NaN avg, 100% loss)\n"),
        "{stdout}"
    );
    let e = err(&o);
    assert!(e.contains("192.0.2.1 : xmt/rcv/%loss = 2/0/100%\n"), "{e}");
    assert!(
        e.contains("127.0.0.1 : xmt/rcv/%loss = 2/2/0%, min/avg/max = "),
        "{e}"
    );
}

#[test]
fn testnet_stats_and_json() {
    let Some(o) = run_isolated(&["-s", "-t", "50", "-r", "2", "192.0.2.1"]) else {
        return;
    };
    let e = err(&o);
    assert!(e.contains("       0 alive\n       1 unreachable\n"), "{e}");
    assert!(
        e.contains("       3 timeouts (waiting for response)\n"),
        "{e}"
    );
    assert!(e.contains("       3 ICMP Echo requests sent\n"), "{e}");
    assert!(e.contains("       - ms (min round trip time)\n"), "{e}");

    let o = run_isolated(&["--json", "-t", "50", "-r", "0", "127.0.0.1", "192.0.2.9"]).unwrap();
    assert_eq!(o.status.code(), Some(1));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["targets"][0]["status"], "alive");
    assert_eq!(v["targets"][1]["status"], "unreachable");
    assert_eq!(v["targets"][1]["loss_pct"], 100);
    assert!(v["targets"][1]["rtt_ms"]["min"].is_null());
    assert_eq!(v["summary"]["unreachable"], 1);
}

#[test]
fn testnet_timeout_and_backoff_timing() {
    // 100 ms, then 150 ms, then 225 ms: about 475 ms before giving up.
    let start = std::time::Instant::now();
    let Some(o) = run_isolated(&["-t", "100", "-r", "2", "192.0.2.3"]) else {
        return;
    };
    let took = start.elapsed();
    assert_eq!(o.status.code(), Some(1));
    assert!(took >= std::time::Duration::from_millis(470), "{took:?}");
    assert!(took < std::time::Duration::from_millis(3000), "{took:?}");
}

/// In count mode the default timeout is the -p period (up to 2000 ms), so a
/// 700 ms round trip with -p 1000 counts as a reply. Needs netem for the delay.
#[test]
fn count_mode_default_timeout_follows_period() {
    let ns = Command::new("unshare").args(["-rn", "true"]).status();
    if !ns.is_ok_and(|s| s.success()) {
        eprintln!("skipping: cannot create an isolated network namespace");
        return;
    }
    let o = Command::new("unshare")
        .args(["-rn", "sh", "-c"])
        .arg(
            "ip link set lo up && tc qdisc add dev lo root netem delay 350ms || exit 77; \
             exec \"$@\"",
        )
        .args(["sh", BIN, "-q", "-c", "1", "-p", "1000", "127.0.0.1"])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    if o.status.code() == Some(77) {
        eprintln!("skipping: netem not available");
        return;
    }
    let e = err(&o);
    assert!(e.contains("127.0.0.1 : xmt/rcv/%loss = 1/1/0%"), "{e}");
    assert_eq!(o.status.code(), Some(0), "{e}");
}
