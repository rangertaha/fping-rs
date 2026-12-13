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
        out.contains("same: 0, known differences: 15, unexpected differences: 74"),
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
