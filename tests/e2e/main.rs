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

// A veth pair with nothing on the far end. ARP and neighbour discovery for
// 198.51.100.7 and 2001:db8::7 give up after one try, and the kernel then
// answers each ping with an ICMP error from 198.51.100.1 or 2001:db8::1.
// Ping sockets are allowed for the namespace's root.
const NETNS_VETH: &str = "ip link set lo up && \
    ip link add v0 type veth peer name v1 && ip link set v1 up && \
    ip addr add 198.51.100.1/24 dev v0 && ip -6 addr add 2001:db8::1/64 dev v0 nodad && \
    ip link set v0 up && \
    for f in ipv4 ipv6; do \
        echo 1 > /proc/sys/net/$f/neigh/v0/mcast_solicit && \
        echo 100 > /proc/sys/net/$f/neigh/v0/retrans_time_ms || exit 1; \
    done && \
    echo '0 0' > /proc/sys/net/ipv4/ping_group_range && exec \"$@\"";

fn run(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

/// Runs the binary in an isolated namespace. None if that isn't possible here.
fn run_isolated(args: &[&str]) -> Option<Output> {
    run_isolated_cmd(&[&[BIN], args].concat())
}

/// Runs a command, which may wrap the binary, in an isolated namespace.
fn run_isolated_cmd(argv: &[&str]) -> Option<Output> {
    let mut cmd = Command::new("unshare");
    cmd.args(["-rn", "sh", "-c", NETNS_SETUP, "sh"])
        .args(argv)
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

/// stderr without the note printed when falling back to raw sockets.
fn errors(o: &Output) -> String {
    err(o)
        .lines()
        .filter(|l| !l.starts_with("fping-rs: unprivileged"))
        .map(|l| format!("{l}\n"))
        .collect()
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
       N other ICMP received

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
    assert!(e.contains("\n - ms (min round trip time)\n"), "{e}");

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

/// Addresses without a reverse DNS name keep the address, as in fping.
#[test]
fn testnet_reverse_name_missing() {
    let Some(o) = run_isolated(&["-A", "-n", "-t", "50", "-r", "0", "192.0.2.1"]) else {
        return;
    };
    assert_eq!(o.status.code(), Some(1), "{}", err(&o));
    assert_eq!(out(&o), "192.0.2.1 (192.0.2.1) is unreachable\n");
    let o = run_isolated(&["-d", "-t", "50", "-r", "0", "192.0.2.1"]).unwrap();
    assert_eq!(out(&o), "192.0.2.1 is unreachable\n");
}

/// -C shows - for each ping without a reply.
#[test]
fn testnet_verbose_count() {
    let args = [
        "-C",
        "2",
        "-q",
        "-p",
        "50",
        "-t",
        "50",
        "127.0.0.1",
        "192.0.2.1",
    ];
    let Some(o) = run_isolated(&args) else {
        return;
    };
    assert_eq!(o.status.code(), Some(1), "{}", err(&o));
    assert_eq!(out(&o), "");
    assert_eq!(shape(&errors(&o)), "N : N N\nN : - -\n");
    assert!(err(&o).contains("192.0.2.1 : - -\n"), "{}", err(&o));
}

/// -o counts the lost pings times the period.
#[test]
fn testnet_outage() {
    let Some(o) = run_isolated(&["-o", "-q", "-c", "3", "-p", "50", "-t", "40", "192.0.2.1"])
    else {
        return;
    };
    assert_eq!(o.status.code(), Some(1), "{}", err(&o));
    assert_eq!(
        errors(&o),
        "192.0.2.1 : xmt/rcv/%loss = 3/0/100%, outage(ms) = 150\n"
    );
}

/// -x decides the exit code by the number of alive targets alone.
#[test]
fn testnet_reachable_threshold() {
    let args = ["-t", "50", "-r", "0", "127.0.0.1", "192.0.2.1"];
    let Some(o) = run_isolated(&[&["-x", "2"], &args[..]].concat()) else {
        return;
    };
    assert_eq!(o.status.code(), Some(1), "{}", err(&o));
    assert_eq!(
        out(&o),
        "Not enough hosts reachable (required: 2, reachable: 1)\n"
    );
    let o = run_isolated(&[&["-x", "1", "-u"], &args[..]].concat()).unwrap();
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    assert_eq!(
        out(&o),
        "192.0.2.1\nEnough hosts reachable (required: 1, reachable: 1)\n"
    );
}

/// Loop mode exits 1 after Ctrl-C if a target never answered.
#[test]
fn testnet_loop_mode_exit_code() {
    let argv = [
        "timeout",
        "--preserve-status",
        "-s",
        "INT",
        "0.5",
        BIN,
        "-l",
        "-p",
        "100",
        "-t",
        "50",
        "127.0.0.1",
        "192.0.2.1",
    ];
    let Some(o) = run_isolated_cmd(&argv) else {
        return;
    };
    assert_eq!(o.status.code(), Some(1), "{}", err(&o));
    let stdout = out(&o);
    assert!(
        stdout.contains("192.0.2.1 : [0], timed out (NaN avg, 100% loss)\n"),
        "{stdout}"
    );
    assert!(stdout.contains("127.0.0.1 : [2], 64 bytes"), "{stdout}");
    let e = err(&o);
    assert!(e.contains("\n192.0.2.1 : xmt/rcv/%loss = "), "{e}");
}

/// A target with no route gets fping's send error line and is unreachable.
#[test]
fn testnet_send_error() {
    let Some(o) = run_isolated(&["-r", "0", "127.0.0.1", "10.255.0.1"]) else {
        return;
    };
    assert_eq!(o.status.code(), Some(1), "{}", err(&o));
    assert_eq!(out(&o), "127.0.0.1 is alive\n10.255.0.1 is unreachable\n");
    assert_eq!(
        errors(&o),
        "10.255.0.1: error while sending ping: Network is unreachable\n"
    );
    // -x hides it along with the per-target lines.
    let o = run_isolated(&["-x", "1", "-r", "0", "127.0.0.1", "10.255.0.1"]).unwrap();
    assert_eq!(o.status.code(), Some(0), "{}", err(&o));
    assert_eq!(errors(&o), "");
}

/// Runs the binary next to a veth pair (see NETNS_VETH). None if that
/// isn't possible here.
fn run_veth(args: &[&str]) -> Option<Output> {
    let probe = Command::new("unshare")
        .args(["-rn", "sh", "-c", NETNS_VETH, "sh", "true"])
        .output()
        .ok()?;
    if !probe.status.success() {
        eprintln!(
            "skipping: cannot set up a veth pair in a namespace: {}",
            err(&probe)
        );
        return None;
    }
    let o = Command::new("unshare")
        .args(["-rn", "sh", "-c", NETNS_VETH, "sh", BIN])
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    Some(o)
}

const UNREACHABLE_V4: &str =
    "ICMP Host Unreachable from 198.51.100.1 for ICMP Echo sent to 198.51.100.7\n";
const UNREACHABLE_V6: &str = "ICMPv6 Destination Unreachable (Address Unreachable) \
    from 2001:db8::1 for ICMPv6 Echo Request sent to 2001:db8::7\n";

/// ICMP errors are printed like fping prints them, on ping sockets (read
/// from the error queue) and raw sockets (read as packets) alike, and the
/// pings still time out.
#[test]
fn icmp_errors_reported() {
    for raw in [false, true] {
        for (target, line) in [
            ("198.51.100.7", UNREACHABLE_V4),
            ("2001:db8::7", UNREACHABLE_V6),
        ] {
            let mut args = vec!["-c", "2", "-p", "300", "-t", "1500", target];
            if raw {
                args.push("--raw");
            }
            let Some(o) = run_veth(&args) else {
                return;
            };
            assert_eq!(o.status.code(), Some(1), "{}", err(&o));
            let e = errors(&o);
            assert_eq!(e.matches(line).count(), 2, "raw {raw}: {e}");
            assert!(
                e.contains(&format!("{target} : xmt/rcv/%loss = 2/0/100%")),
                "{e}"
            );
            let timed_out = out(&o).matches("timed out").count();
            assert_eq!(timed_out, 2, "{}", out(&o));
        }
    }
}

/// Every try in the default mode gets its error, -q and --json hide them,
/// and -s counts them.
#[test]
fn icmp_errors_by_mode() {
    let Some(o) = run_veth(&["-r", "1", "-t", "1000", "198.51.100.7", "127.0.0.1"]) else {
        return;
    };
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(errors(&o), UNREACHABLE_V4.repeat(2));
    assert_eq!(out(&o), "127.0.0.1 is alive\n198.51.100.7 is unreachable\n");

    let o = run_veth(&["-q", "-c", "1", "-t", "1000", "198.51.100.7"]).unwrap();
    assert_eq!(errors(&o), "198.51.100.7 : xmt/rcv/%loss = 1/0/100%\n");

    let o = run_veth(&["-u", "-s", "-r", "0", "-t", "1000", "198.51.100.7"]).unwrap();
    assert_eq!(out(&o), "198.51.100.7\n");
    let e = errors(&o);
    assert!(e.starts_with(UNREACHABLE_V4), "{e}");
    assert!(e.contains("       1 other ICMP received\n"), "{e}");

    let o = run_veth(&["--json", "-r", "0", "-t", "1000", "198.51.100.7"]).unwrap();
    assert_eq!(errors(&o), "");
    let v: serde_json::Value = serde_json::from_str(&out(&o)).unwrap();
    assert_eq!(v["summary"]["other_icmp"], 1, "{v}");
}
