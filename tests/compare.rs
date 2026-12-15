// Side-by-side check against the original fping, if it is installed.
// Opt in with: cargo test --release --test compare -- --ignored

use std::os::unix::fs::PermissionsExt;
use std::process::Command;

/// Whether fping is on PATH. It is only ever run inside a namespace.
fn have_fping() -> bool {
    Command::new("sh")
        .args(["-c", "command -v fping"])
        .output()
        .is_ok_and(|o| o.status.success())
}

#[test]
#[ignore = "needs fping and unprivileged user namespaces; run with --ignored"]
fn matches_fping() {
    if !have_fping() {
        eprintln!("skipping: fping is not installed");
        return;
    }
    let o = Command::new("sh")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/compare.sh"))
        .arg(env!("CARGO_BIN_EXE_fping-rs"))
        .output()
        .unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    println!("{out}");
    assert!(
        o.status.success(),
        "{out}\n{}",
        String::from_utf8_lossy(&o.stderr)
    );
}

/// fping and fping-rs next to a veth pair with nothing on the far end, so
/// every ping to 198.51.100.7 gets an ICMP host unreachable from the kernel.
/// Returns exit code, stdout and stderr.
fn icmp_error_run(tool: &str, args: &[&str]) -> (Option<i32>, String, String) {
    let script = r#"
        ip link set lo up
        ip link add v0 type veth peer name v1 && ip link set v1 up
        ip addr add 198.51.100.1/24 dev v0 && ip link set v0 up
        echo 1 > /proc/sys/net/ipv4/neigh/v0/mcast_solicit
        echo 100 > /proc/sys/net/ipv4/neigh/v0/retrans_time_ms
        echo "0 0" > /proc/sys/net/ipv4/ping_group_range
        tool=$1; shift
        exec "$tool" "$@"
    "#;
    let o = Command::new("unshare")
        .args(["-rn", "sh", "-c", script, "sh", tool])
        .args(args)
        .output()
        .unwrap();
    (
        o.status.code(),
        String::from_utf8_lossy(&o.stdout).into_owned(),
        String::from_utf8_lossy(&o.stderr).into_owned(),
    )
}

/// ICMP errors are printed as fping prints them, in the same modes. fping
/// reads them from a raw socket, fping-rs here from a ping socket's error
/// queue.
#[test]
#[ignore = "needs fping and unprivileged user namespaces; run with --ignored"]
fn icmp_errors_match_fping() {
    if !have_fping() {
        eprintln!("skipping: fping is not installed");
        return;
    }
    for args in [
        "-c 2 -p 300 -t 1500 198.51.100.7",
        "-r 1 -t 1000 198.51.100.7 127.0.0.1",
        "-a -r 0 -t 1000 198.51.100.7",
        "-u -r 0 -t 1000 198.51.100.7",
        "-q -c 1 -t 1000 198.51.100.7",
        "-C 1 -t 1000 198.51.100.7",
    ] {
        let args: Vec<&str> = args.split_whitespace().collect();
        let want = icmp_error_run("fping", &args);
        let got = icmp_error_run(env!("CARGO_BIN_EXE_fping-rs"), &args);
        assert_eq!(got, want, "{args:?}");
    }
}

/// fping and fping-rs in a namespace where loopback has this netem qdisc,
/// and 192.0.2.1 goes to a dummy interface, so the run can last long enough
/// for every reply. Returns exit code, stdout and stderr, with times masked.
fn netem_run(netem: &str, tool: &str, args: &[&str]) -> (Option<i32>, String, String) {
    let script = r#"
        ip link set lo up
        tc qdisc add dev lo root netem $1 || exit 77
        shift
        ip link add d0 type dummy && ip link set d0 up
        ip addr add 192.0.2.254/24 dev d0
        echo "0 0" > /proc/sys/net/ipv4/ping_group_range
        tool=$1; shift
        exec "$tool" "$@"
    "#;
    let o = Command::new("unshare")
        .args(["-rn", "sh", "-c", script, "sh", netem, tool])
        .args(args)
        .output()
        .unwrap();
    let mask = |b: &[u8]| {
        String::from_utf8_lossy(b)
            .lines()
            .map(|l| {
                l.split(' ')
                    .map(|w| {
                        if w.contains('.') && w.parse::<f64>().is_ok() {
                            "N"
                        } else {
                            w
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .map(|l| match l.find("min/avg/max") {
                Some(i) => l[..i].to_string(),
                None => l,
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    (o.status.code(), mask(&o.stdout), mask(&o.stderr))
}

/// Loopback sends every packet twice, so each ping to it gets four replies.
fn duplicate_run(tool: &str, args: &[&str]) -> (Option<i32>, String, String) {
    netem_run("duplicate 100% delay 5ms", tool, args)
}

/// The number on the -s "replies received" line.
fn replies_received(run: (Option<i32>, String, String)) -> Option<String> {
    run.2
        .lines()
        .find(|l| l.to_lowercase().contains("replies received"))
        .and_then(|l| l.split_whitespace().next().map(str::to_string))
}

/// Duplicate replies are reported as fping reports them, in the modes
/// where fping reports them, and -s counts them as fping does.
#[test]
#[ignore = "needs fping and unprivileged user namespaces; run with --ignored"]
fn duplicates_match_fping() {
    if !have_fping() {
        eprintln!("skipping: fping is not installed");
        return;
    }
    if duplicate_run("true", &[]).0 == Some(77) {
        eprintln!("skipping: netem not available");
        return;
    }
    for args in [
        "-t 300 -r 0 127.0.0.1 ::1 192.0.2.1",
        "-q -t 300 -r 0 127.0.0.1 192.0.2.1",
        "-A -n -t 300 -r 0 127.0.0.1 192.0.2.1",
        "-c 2 -p 100 -t 300 -q 127.0.0.1 192.0.2.1",
        "-C 2 -p 100 -t 300 -q 127.0.0.1 192.0.2.1",
        "-a -c 2 -p 100 -t 300 127.0.0.1 192.0.2.1",
    ] {
        let args: Vec<&str> = args.split_whitespace().collect();
        let want = duplicate_run("fping", &args);
        let got = duplicate_run(env!("CARGO_BIN_EXE_fping-rs"), &args);
        assert!(want.2.contains("duplicate for [0]"), "{args:?}: {want:?}");
        assert_eq!(got, want, "{args:?}");
    }
    let args = ["-s", "-q", "-t", "300", "-r", "0", "127.0.0.1", "192.0.2.1"];
    let want = replies_received(duplicate_run("fping", &args));
    assert_eq!(want.as_deref(), Some("4"));
    assert_eq!(
        replies_received(duplicate_run(env!("CARGO_BIN_EXE_fping-rs"), &args)),
        want
    );
}

/// Replies that come back after their ping timed out count in -s like in
/// fping. Loopback adds 120 ms to each round trip here.
#[test]
#[ignore = "needs fping and unprivileged user namespaces; run with --ignored"]
fn late_replies_match_fping() {
    if !have_fping() {
        eprintln!("skipping: fping is not installed");
        return;
    }
    if netem_run("delay 60ms", "true", &[]).0 == Some(77) {
        eprintln!("skipping: netem not available");
        return;
    }
    for (args, n) in [
        ("-s -q -c 3 -p 500 -t 100 127.0.0.1", "2"),
        ("-s -c 2 -p 300 -t 100 127.0.0.1 192.0.2.1", "1"),
        ("-s -t 50 -r 1 127.0.0.1 192.0.2.1", "1"),
    ] {
        let args: Vec<&str> = args.split_whitespace().collect();
        let want = netem_run("delay 60ms", "fping", &args);
        let got = netem_run("delay 60ms", env!("CARGO_BIN_EXE_fping-rs"), &args);
        assert_eq!(
            replies_received(want.clone()).as_deref(),
            Some(n),
            "{want:?}"
        );
        assert_eq!(replies_received(got), replies_received(want), "{args:?}");
    }
}

/// Every case counts, so a fake fping that never matches must fail the run.
#[test]
#[ignore = "needs unprivileged user namespaces; run with --ignored"]
fn compare_script_counts_every_case() {
    let dir = std::env::temp_dir().join(format!("fping-rs-compare-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fake = dir.join("fping");
    std::fs::write(&fake, "#!/bin/sh\necho fake\n").unwrap();
    let mut perm = std::fs::metadata(&fake).unwrap().permissions();
    perm.set_mode(0o755);
    std::fs::set_permissions(&fake, perm).unwrap();
    let o = Command::new("sh")
        .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/compare.sh"))
        .arg(env!("CARGO_BIN_EXE_fping-rs"))
        .env("FPING", &fake)
        .output()
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    let out = String::from_utf8_lossy(&o.stdout);
    assert!(
        out.contains("same: 0, known differences: 15, unexpected differences: 78"),
        "{out}"
    );
    assert_eq!(o.status.code(), Some(1), "{out}");
}

mod generated {
    use proptest::prelude::*;
    use std::process::Command;

    /// Runs fping, then fping-rs, with the same arguments inside one throwaway
    /// network namespace that has only loopback. Returns (exit, stdout,
    /// stderr) for each, with round trip times masked.
    fn both(args: &str) -> [(i32, String, String); 2] {
        let script = r#"
            ip link set lo up
            echo "0 0" > /proc/sys/net/ipv4/ping_group_range
            tool=$1; shift
            exec "$tool" "$@"
        "#;
        let run = |tool: &str| {
            let o = Command::new("unshare")
                .args(["-rn", "sh", "-c", script, "sh", tool])
                .args(args.split_whitespace())
                .output()
                .unwrap();
            let mask = |b: &[u8]| {
                String::from_utf8_lossy(b)
                    .split(['\n'])
                    .map(|l| match l.find("min/avg/max") {
                        Some(i) => l[..i].to_string(),
                        None => l.to_string(),
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            (
                o.status.code().unwrap_or(-1),
                mask(&o.stdout),
                mask(&o.stderr),
            )
        };
        [run("fping"), run(env!("CARGO_BIN_EXE_fping-rs"))]
    }

    fn fping_ok() -> bool {
        let ok = super::have_fping()
            && Command::new("unshare")
                .args(["-rn", "true"])
                .status()
                .is_ok_and(|s| s.success());
        if !ok {
            eprintln!("skipping: needs fping and unprivileged user namespaces");
        }
        ok
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(8))]

        /// -g with a generated block or start and end address in loopback
        /// lists the same hosts in the same order as fping.
        #[test]
        #[ignore = "needs fping and unprivileged user namespaces; run with --ignored"]
        fn generate_matches_fping(
            b in any::<u8>(),
            c in any::<u8>(),
            d in any::<u8>(),
            prefix in 27u32..=32,
            len in 0u8..12,
            cidr in any::<bool>(),
        ) {
            if !fping_ok() {
                return Ok(());
            }
            let args = if cidr {
                format!("-a -g 127.{b}.{c}.{d}/{prefix}")
            } else {
                format!("-a -g 127.{b}.{c}.{d} 127.{b}.{c}.{}", d.saturating_add(len))
            };
            let [a, r] = both(&args);
            prop_assert_eq!(a, r, "{}", args);
        }

        /// Count mode pads names of generated lengths to the same columns
        /// as fping, on the per-ping and the summary lines.
        #[test]
        #[ignore = "needs fping and unprivileged user namespaces; run with --ignored"]
        fn count_mode_columns_match_fping(
            hosts in prop::collection::vec((any::<u8>(), any::<u8>(), 1u8..255), 1..4),
        ) {
            if !fping_ok() {
                return Ok(());
            }
            let names: Vec<String> = hosts.iter().map(|(b, c, d)| format!("127.{b}.{c}.{d}")).collect();
            let args = format!("-q -c 1 {}", names.join(" "));
            let [a, r] = both(&args);
            prop_assert_eq!(a, r, "{}", args);
        }

        /// The same for -C's summary, with the times masked.
        #[test]
        #[ignore = "needs fping and unprivileged user namespaces; run with --ignored"]
        fn vcount_columns_match_fping(
            hosts in prop::collection::vec((any::<u8>(), any::<u8>(), 1u8..255), 1..4),
            count in 1u32..3,
        ) {
            if !fping_ok() {
                return Ok(());
            }
            let names: Vec<String> = hosts.iter().map(|(b, c, d)| format!("127.{b}.{c}.{d}")).collect();
            let args = format!("-q -p 20 -C {count} {}", names.join(" "));
            let [a, r] = both(&args);
            let times = |s: &str| -> String {
                s.split(' ').map(|w| if w.contains('.') && !w.starts_with("127.") { "X" } else { w }).collect::<Vec<_>>().join(" ")
            };
            prop_assert_eq!((a.0, times(&a.2)), (r.0, times(&r.2)), "{}", args);
        }
    }
}
