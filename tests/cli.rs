// Integration tests. They only send packets to loopback addresses, except the
// #[ignore] ones, which run inside a throwaway network namespace (unshare -rn).

use std::io::Write;
use std::process::{Command, Output, Stdio};

const BIN: &str = env!("CARGO_BIN_EXE_fping-rs");

fn run(args: &[&str]) -> Output {
    Command::new(BIN)
        .args(args)
        .stdin(Stdio::null())
        .output()
        .unwrap()
}

fn stdout(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn stderr(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

/// False when this host allows neither ping sockets nor raw sockets for us.
fn icmp_ok() -> bool {
    let o = run(&["-r", "0", "127.0.0.1"]);
    if o.status.code() == Some(4) {
        eprintln!("skipping: no ICMP socket available: {}", stderr(&o));
        return false;
    }
    true
}

fn ipv6_loopback() -> bool {
    std::fs::read_to_string("/proc/net/if_inet6")
        .map(|s| {
            s.lines()
                .any(|l| l.starts_with("00000000000000000000000000000001"))
        })
        .unwrap_or(false)
}

#[test]
fn loopback_v4_alive() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["127.0.0.1"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert_eq!(stdout(&o), "127.0.0.1 is alive\n");
}

/// Ctrl-C stops a count mode run but still prints the summaries, and
/// SIGQUIT prints the counts so far, like fping. Loopback only.
#[test]
fn loopback_quit_then_interrupt() {
    if !icmp_ok() {
        return;
    }
    let child = Command::new(BIN)
        .args(["-s", "-c", "50", "-p", "150", "127.0.0.1"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let pid = child.id() as libc::pid_t;
    std::thread::sleep(std::time::Duration::from_millis(350));
    // SAFETY: pid is our own child, still running.
    unsafe { libc::kill(pid, libc::SIGQUIT) };
    std::thread::sleep(std::time::Duration::from_millis(400));
    unsafe { libc::kill(pid, libc::SIGINT) };
    let o = child.wait_with_output().unwrap();
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let err = stderr(&o);
    let lines: Vec<&str> = err
        .lines()
        .filter(|l| !l.starts_with("fping-rs:"))
        .collect();
    // "4/4/0%, ..." -> 4, checking that every ping counted was answered.
    let counted = |line: &str| -> u32 {
        let rest = line
            .strip_prefix("127.0.0.1 : xmt/rcv/%loss = ")
            .unwrap_or_else(|| panic!("{err}"));
        let n = rest.split('/').next().unwrap();
        assert!(
            rest.starts_with(&format!("{n}/{n}/0%, min/avg/max = ")),
            "{err}"
        );
        n.parse().unwrap()
    };
    // A blank line, then the clock and the counts so far.
    assert_eq!(lines[0], "", "{err}");
    assert!(
        lines[1].starts_with('[') && lines[1].ends_with(']'),
        "{err}"
    );
    let early = counted(lines[2]);
    // Then the usual summary, cut short.
    assert_eq!(lines[3], "", "{err}");
    let total = counted(lines[4]);
    assert!(early >= 1 && total > early && total < 50, "{err}");
    let sent = format!("{total:>8} ICMP Echo requests sent\n");
    assert!(err.contains(&sent), "{err}");
    assert_eq!(stdout(&o).lines().count(), total as usize, "{}", stdout(&o));
}

#[test]
fn loopback_v6_alive() {
    if !icmp_ok() || !ipv6_loopback() {
        return;
    }
    let o = run(&["-e", "::1"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let out = stdout(&o);
    assert!(out.starts_with("::1 is alive ("), "{out}");
    assert!(out.trim_end().ends_with(" ms)"), "{out}");
}

#[test]
fn count_mode_output() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["-c", "3", "-p", "50", "127.0.0.1", "localhost"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let out = stdout(&o);
    assert_eq!(out.lines().count(), 6, "{out}");
    assert!(out.contains("127.0.0.1 : [2], 64 bytes, "), "{out}");
    let err = stderr(&o);
    assert!(
        err.contains("127.0.0.1 : xmt/rcv/%loss = 3/3/0%, min/avg/max = "),
        "{err}"
    );
    assert!(err.contains("localhost : xmt/rcv/%loss = 3/3/0%"), "{err}");
}

#[test]
fn quiet_and_size() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["-q", "-c", "2", "-p", "20", "-b", "100", "127.0.0.1"]);
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(stdout(&o), "");
    assert!(stderr(&o).contains("2/2/0%"));
    let o = run(&["-c", "1", "-b", "100", "127.0.0.1"]);
    assert!(stdout(&o).contains("108 bytes"), "{}", stdout(&o));
}

#[test]
fn generate_cidr_and_ranges() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["-g", "127.0.0.0/30"]);
    assert_eq!(stdout(&o), "127.0.0.1 is alive\n127.0.0.2 is alive\n");
    let o = run(&["-g", "127.0.0.5", "127.0.0.6"]);
    assert_eq!(stdout(&o), "127.0.0.5 is alive\n127.0.0.6 is alive\n");
    let o = run(&["127.0.0.10-12"]);
    assert_eq!(stdout(&o).lines().count(), 3);
    assert_eq!(o.status.code(), Some(0));
}

/// A temp dir for one test. Tests run in parallel in one process, so each
/// needs its own name.
fn test_dir(test: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("fping-rs-{test}-{}", std::process::id()))
}

#[test]
fn targets_from_file_and_stdin() {
    if !icmp_ok() {
        return;
    }
    let dir = test_dir("file");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("hosts.txt");
    std::fs::write(&path, "# loopback\n127.0.0.1\n\n127.0.0.2  # second\n").unwrap();
    let o = run(&["-f", path.to_str().unwrap()]);
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(stdout(&o), "127.0.0.1 is alive\n127.0.0.2 is alive\n");

    let mut child = Command::new(BIN)
        .args(["-f", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"127.0.0.3\n")
        .unwrap();
    let o = child.wait_with_output().unwrap();
    assert_eq!(stdout(&o), "127.0.0.3 is alive\n");
}

#[test]
fn filters_and_names() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["-u", "127.0.0.1"]);
    assert_eq!(stdout(&o), "");
    let o = run(&["-a", "-A", "-4", "localhost"]);
    assert_eq!(stdout(&o), "127.0.0.1\n");
}

#[test]
fn json_output() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["--json", "-c", "2", "-p", "20", "127.0.0.1", "-4", "::1"]);
    assert_eq!(o.status.code(), Some(2));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["format"], 1);
    assert_eq!(v["mode"], "icmp");
    assert_eq!(v["summary"]["targets"], 1);
    assert_eq!(v["summary"]["alive"], 1);
    assert_eq!(v["summary"]["unknown"], 1);
    let t = v["targets"].as_array().unwrap();
    assert_eq!(t[0]["status"], "alive");
    assert_eq!(t[0]["sent"], 2);
    assert_eq!(t[0]["received"], 2);
    assert!(t[0]["rtt_ms"]["avg"].is_number());
    assert_eq!(t[1]["status"], "unknown");
}

#[test]
fn stats_summary() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["-s", "127.0.0.1"]);
    let err = stderr(&o);
    assert!(err.contains("       1 targets"), "{err}");
    assert!(err.contains("       1 alive"), "{err}");
    assert!(err.contains("ICMP Echo replies received"), "{err}");
    assert!(err.contains("sec (elapsed real time)"), "{err}");
}

#[test]
fn invalid_args_exit_3() {
    for args in [
        &["-c", "0", "127.0.0.1"][..],
        &["--bogus"],
        &["-g", "127.0.0.0/33"],
        &["-g", "10.0.0.0/8"],
        &["127.0.0.5-127.0.0.1"],
        &["-a", "-u", "127.0.0.1"],
        &["-B", "0.5", "127.0.0.1"],
    ] {
        let o = run(args);
        assert_eq!(o.status.code(), Some(3), "args {args:?}: {}", stderr(&o));
    }
}

/// Unknown targets are listed in JSON unless -a asks for alive ones only.
#[test]
fn json_unknown_targets_and_filters() {
    let o = run(&["--json", "-4", "::1"]);
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(stderr(&o), "");
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["targets"][0]["target"], "::1");
    assert_eq!(v["targets"][0]["status"], "unknown");
    assert_eq!(
        v["targets"][0]["error"],
        "Address family for hostname not supported"
    );
    assert_eq!(v["summary"]["unknown"], 1);
    assert_eq!(v["summary"]["sent"], 0);

    let o = run(&["--json", "-a", "-4", "::1"]);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["targets"].as_array().unwrap().len(), 0);
    assert_eq!(v["summary"]["unknown"], 1);

    let o = run(&["--json", "-u", "-4", "::1"]);
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["targets"].as_array().unwrap().len(), 1);
}

/// A failed write of the results is a system error, even when nothing was
/// pinged because no target resolved.
#[test]
fn json_write_error_exit_4() {
    let full = std::fs::OpenOptions::new()
        .write(true)
        .open("/dev/full")
        .unwrap();
    let o = Command::new(BIN)
        .args(["--json", "-4", "::1"])
        .stdin(Stdio::null())
        .stdout(full)
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(4));
    assert!(
        stderr(&o).starts_with("fping-rs: writing output: No space left on device"),
        "{}",
        stderr(&o)
    );
}

#[test]
fn help_exits_0() {
    let o = run(&["--help"]);
    assert_eq!(o.status.code(), Some(0));
    assert!(stdout(&o).contains("--arp"));
}

#[test]
fn address_not_found_exit_2() {
    let o = run(&["-4", "::1"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(stderr(&o).contains("::1: "));
}

/// Like fping, -x has nothing to say when no target resolved.
#[test]
fn reachable_without_targets_exit_2() {
    for args in [
        &["-x", "1", "-4", "::1"][..],
        &["-x", "1", "-c", "1", "-q", "-4", "::1"],
    ] {
        let o = run(args);
        assert_eq!(o.status.code(), Some(2), "{args:?}: {}", stderr(&o));
        assert_eq!(stdout(&o), "", "{args:?}");
    }
}

/// The limit applies to the whole list, not just to each block.
#[test]
fn too_many_targets_exit_3() {
    let o = run(&["10.0.0.0/12", "10.16.0.0/30", "10.32.0.1"]);
    assert_eq!(o.status.code(), Some(3), "{}", stderr(&o));
    assert_eq!(
        stderr(&o),
        "fping-rs: too many targets (limit is 1048576)\n"
    );
    assert_eq!(stdout(&o), "");
}

/// The limit is checked while the list is built, so many large blocks are
/// refused without first expanding all of them. Nothing is sent: the check
/// fails before any socket is opened.
#[test]
fn too_many_targets_refused_early() {
    let blocks: Vec<String> = (0..16).map(|i| format!("10.{}.0.0/12", i * 16)).collect();
    let o = Command::new("sh")
        .args(["-c", r#"ulimit -v 400000 && exec "$@""#, "sh", BIN])
        .args(&blocks)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(3), "{}", stderr(&o));
    assert_eq!(
        stderr(&o),
        "fping-rs: too many targets (limit is 1048576)\n"
    );
}

#[test]
fn wrong_family_literals_exit_2() {
    let o = run(&["-6", "127.0.0.1"]);
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(
        stderr(&o),
        "127.0.0.1: Address family for hostname not supported\n"
    );
    // -q hides the error but not the exit code.
    let o = run(&["-q", "-6", "127.0.0.1"]);
    assert_eq!(o.status.code(), Some(2));
    assert_eq!(stderr(&o), "");
}

/// Like fping, nothing is pinged when no target resolves, so count mode and
/// -s print no summary, not even the blank line before it.
#[test]
fn no_summary_without_targets() {
    let error = "127.0.0.1: Address family for hostname not supported\n";
    for (args, err) in [
        (&["-c", "1"][..], error),
        (&["-s"], error),
        (&["-s", "-c", "2", "-q"], ""),
    ] {
        let o = run(&[args, &["-6", "127.0.0.1"]].concat());
        assert_eq!(o.status.code(), Some(2), "{args:?}");
        assert_eq!(stdout(&o), "", "{args:?}");
        assert_eq!(stderr(&o), err, "{args:?}");
    }
}

#[test]
fn bad_target_specs_exit_3() {
    for (arg, msg) in [
        ("10.0.0.0/x", "invalid prefix length: /x"),
        ("nothost/24", "invalid CIDR block: nothost/24"),
        ("10.0.0.9-300", "invalid address range: 10.0.0.9-300"),
    ] {
        let o = run(&[arg]);
        assert_eq!(o.status.code(), Some(3), "{arg}");
        assert_eq!(stderr(&o), format!("fping-rs: {msg}\n"));
    }
    let o = run(&["-g", "localhost"]);
    assert_eq!(o.status.code(), Some(3));
    assert!(stderr(&o).contains("-g needs a CIDR block or range"));
}

/// Like fping, an empty target list ends the run with exit 1 and no
/// output, from a file or from stdin.
#[test]
fn empty_target_list_exit_1() {
    let dir = test_dir("empty");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("hosts.txt");
    std::fs::write(&path, "# nothing here\n\n").unwrap();
    let path = path.to_str().unwrap();
    for args in [
        vec!["-f", path],
        vec!["-s", "-f", path],
        vec!["-x", "1", "-f", path],
        vec!["-c", "1", "-f", path],
    ] {
        let o = run(&args);
        assert_eq!(o.status.code(), Some(1), "{args:?}");
        assert_eq!((stdout(&o), stderr(&o)), (String::new(), String::new()));
    }
    let o = Command::new(env!("CARGO_BIN_EXE_fping-rs"))
        .stdin(std::fs::File::open(path).unwrap())
        .output()
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(o.status.code(), Some(1));
    assert_eq!((stdout(&o), stderr(&o)), (String::new(), String::new()));
}

#[test]
fn missing_file_exit_4() {
    let o = run(&["-f", "/nonexistent/fping-rs/hosts"]);
    assert_eq!(o.status.code(), Some(4));
}

/// A target file that opens but can't be read is a system error, and says
/// which file.
#[test]
fn unreadable_file_exit_4() {
    let o = run(&["-f", "/"]);
    assert_eq!(o.status.code(), Some(4));
    assert!(
        stderr(&o).starts_with("fping-rs: reading /: "),
        "{}",
        stderr(&o)
    );
}

/// File names don't have to be UTF-8, and a target file with a bad target
/// in it is a usage error that names the target.
#[test]
fn file_name_not_utf8() {
    use std::os::unix::ffi::OsStrExt;
    let dir = test_dir("utf8");
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(std::ffi::OsStr::from_bytes(b"hosts-\xff"));
    std::fs::write(&path, "10.0.0.9-10.0.0.1\n").unwrap();
    let o = Command::new(BIN)
        .arg("-f")
        .arg(&path)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    std::fs::remove_dir_all(&dir).unwrap();
    assert_eq!(o.status.code(), Some(3), "{}", stderr(&o));
    assert!(stderr(&o).contains("10.0.0.9 10.0.0.1"), "{}", stderr(&o));
    let o = Command::new(BIN)
        .arg("-f")
        .arg(std::ffi::OsStr::from_bytes(b"/nonexistent/\xff"))
        .output()
        .unwrap();
    assert_eq!(o.status.code(), Some(4), "{}", stderr(&o));
    assert!(
        stderr(&o).starts_with("fping-rs: opening /nonexistent/\u{fffd}: "),
        "{}",
        stderr(&o)
    );
}

/// Backoff values that aren't numbers in range, including NaN and infinity,
/// are refused before anything is sent.
#[test]
fn backoff_out_of_range_exit_3() {
    for b in ["NaN", "inf", "0", "5.01", "0.99"] {
        let o = run(&["-B", b, "127.0.0.1"]);
        assert_eq!(o.status.code(), Some(3), "-B {b}");
        assert_eq!(
            stderr(&o),
            "fping-rs: backoff must be between 1.0 and 5.0\n",
            "-B {b}"
        );
    }
}

/// Numbers out of range for an option are usage errors.
#[test]
fn option_ranges_exit_3() {
    for args in [
        &["-b", "65001"][..],
        &["-p", "0"],
        &["-t", "0"],
        &["-r", "-1"],
        &["-c", "4294967296"],
        &["-i", "x"],
        &["--arp", "--raw"],
        &["-4", "-6"],
    ] {
        let o = run(&[args, &["127.0.0.1"]].concat());
        assert_eq!(o.status.code(), Some(3), "{args:?}: {}", stderr(&o));
        assert_eq!(stdout(&o), "", "{args:?}");
    }
}

#[test]
fn raw_socket_without_privilege() {
    let o = run(&["--raw", "-r", "0", "127.0.0.1"]);
    match o.status.code() {
        Some(4) => assert!(stderr(&o).contains("CAP_NET_RAW"), "{}", stderr(&o)),
        // Running with CAP_NET_RAW.
        code => assert_eq!(code, Some(0), "{}", stderr(&o)),
    }
}

#[test]
fn arp_without_privilege() {
    // Nothing is sent: either the packet socket is refused, or lo is rejected.
    let o = run(&["--arp", "127.0.0.1"]);
    assert_eq!(o.status.code(), Some(4));
    let err = stderr(&o);
    assert!(
        err.contains("CAP_NET_RAW") || err.contains("interface"),
        "{err}"
    );
}

#[test]
fn arp_rejects_ipv6() {
    let o = run(&["--arp", "-6", "::1"]);
    assert_eq!(o.status.code(), Some(3));
}

fn netns_ok() -> bool {
    let ok = Command::new("unshare")
        .args(["-rn", "ip", "link", "set", "lo", "up"])
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false);
    if !ok {
        eprintln!("skipping: unshare -rn or ip not available");
    }
    ok
}

fn in_netns(script: &str) -> Output {
    Command::new("unshare")
        .args(["-rn", "sh", "-c", script, "sh", BIN])
        .output()
        .unwrap()
}

/// An empty namespace has no routes, so 10.255.0.1 fails without leaving the host.
#[test]
#[ignore = "needs unprivileged user namespaces; run with --ignored"]
fn netns_unreachable_and_raw_fallback() {
    if !netns_ok() {
        return;
    }
    let o = in_netns(r#"ip link set lo up; "$1" -t 50 -r 1 127.0.0.1 10.255.0.1"#);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert_eq!(
        stdout(&o),
        "127.0.0.1 is alive\n10.255.0.1 is unreachable\n"
    );
    assert!(
        stderr(&o).contains("10.255.0.1: error while sending ping: Network is unreachable\n"),
        "{}",
        stderr(&o)
    );
    // New namespaces default ping_group_range to "1 0", so this used raw sockets.
    assert!(stderr(&o).contains("using a raw socket"), "{}", stderr(&o));
}

/// Like fping, unreachable hosts are listed at the end in the order given,
/// after the alive ones, whether they timed out or failed to send.
#[test]
#[ignore = "needs unprivileged user namespaces; run with --ignored"]
fn netns_unreachable_listed_last() {
    if !netns_ok() {
        return;
    }
    let o = in_netns(
        r#"ip link set lo up; ip link add d0 type dummy; ip link set d0 up
        ip route add 192.0.2.0/24 dev d0
        "$1" -r 0 -t 50 -i 200 192.0.2.1 10.255.0.1 127.0.0.1
        "$1" -u -r 0 -t 50 -i 200 192.0.2.1 10.255.0.1 127.0.0.1"#,
    );
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert_eq!(
        stdout(&o),
        "127.0.0.1 is alive\n192.0.2.1 is unreachable\n10.255.0.1 is unreachable\n\
         192.0.2.1\n10.255.0.1\n"
    );
}

/// A failed send means no reply can come, so like fping the host is given up
/// on at once instead of after every retry times out.
#[test]
#[ignore = "needs unprivileged user namespaces; run with --ignored"]
fn netns_send_error_gives_up_at_once() {
    if !netns_ok() {
        return;
    }
    let start = std::time::Instant::now();
    let o = in_netns(r#"ip link set lo up; "$1" -s -t 1000 -r 3 10.255.0.1"#);
    assert!(start.elapsed() < std::time::Duration::from_secs(2));
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert_eq!(stdout(&o), "10.255.0.1 is unreachable\n");
    let err = stderr(&o);
    assert!(
        err.contains("       0 timeouts (waiting for response)\n"),
        "{err}"
    );
    assert!(err.contains("       1 ICMP Echo requests sent\n"), "{err}");

    let o = in_netns(r#"ip link set lo up; "$1" -s -c 3 -p 100 -t 1000 10.255.0.1"#);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert_eq!(stdout(&o), "");
    let err = stderr(&o);
    assert!(
        err.contains("10.255.0.1 : xmt/rcv/%loss = 3/0/100%\n"),
        "{err}"
    );
    assert!(
        err.contains("       0 timeouts (waiting for response)\n"),
        "{err}"
    );
}

/// Like fping, send errors are only printed in the default output mode, not
/// with -a, -u or -c.
#[test]
#[ignore = "needs unprivileged user namespaces; run with --ignored"]
fn netns_send_error_hidden_by_filters_and_count() {
    if !netns_ok() {
        return;
    }
    for args in ["-r 0 -a", "-r 0 -u", "-c 1 -t 50"] {
        let o = in_netns(&format!(
            r#"ip link set lo up; "$1" {args} 127.0.0.1 10.255.0.1"#
        ));
        assert_eq!(o.status.code(), Some(1), "{args}: {}", stderr(&o));
        assert!(
            !stderr(&o).contains("error while sending"),
            "{args}: {}",
            stderr(&o)
        );
    }
}

/// Without CAP_NET_RAW and outside ping_group_range, every mode stops with
/// exit 4 and says how to fix it. setpriv drops CAP_NET_RAW in the namespace.
#[test]
#[ignore = "needs unprivileged user namespaces; run with --ignored"]
fn netns_no_privileges() {
    if !netns_ok() {
        return;
    }
    let drop = "setpriv --bounding-set -net_raw --inh-caps -net_raw";
    let o = in_netns(&format!(
        r#"ip link set lo up; command -v setpriv >/dev/null || exit 77; {drop} "$1" -r 0 127.0.0.1"#
    ));
    if o.status.code() == Some(77) {
        eprintln!("skipping: setpriv not available");
        return;
    }
    assert_eq!(o.status.code(), Some(4), "{}", stderr(&o));
    let err = stderr(&o);
    assert!(
        err.starts_with("fping-rs: cannot open IPv4 ICMP raw socket: "),
        "{err}"
    );
    assert!(err.contains("net.ipv4.ping_group_range (now \""), "{err}");
    assert!(err.contains("sudo setcap cap_net_raw+ep "), "{err}");

    let o = in_netns(&format!(r#"{drop} "$1" --raw -r 0 ::1"#));
    assert_eq!(o.status.code(), Some(4));
    assert_eq!(
        stderr(&o),
        "fping-rs: cannot open IPv6 ICMP raw socket: Operation not permitted (os error 1); \
         raw sockets need CAP_NET_RAW\n"
    );

    let o = in_netns(&format!(r#"{drop} "$1" --arp 10.0.0.1"#));
    assert_eq!(o.status.code(), Some(4));
    assert!(
        stderr(&o).starts_with("fping-rs: ARP mode needs a packet socket, which needs CAP_NET_RAW"),
        "{}",
        stderr(&o)
    );
}

/// ARP over a veth pair between two throwaway namespaces.
#[test]
#[ignore = "needs unprivileged user namespaces; run with --ignored"]
fn netns_arp() {
    if !netns_ok() {
        return;
    }
    let script = r#"
        ip link set lo up
        ip link add v0 type veth peer name v1 || exit 99
        unshare -n sleep 10 &
        P=$!
        sleep 0.3
        ip link set v1 netns $P
        nsenter -t $P -n sh -c 'ip addr add 10.9.0.2/24 dev v1; ip link set v1 up'
        ip addr add 10.9.0.1/24 dev v0
        ip link set v0 up
        sleep 1
        "$1" --arp --json -t 200 -r 1 10.9.0.2 10.9.0.3
        rc=$?
        kill $P
        exit $rc
    "#;
    let o = in_netns(script);
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["mode"], "arp");
    assert_eq!(v["targets"][0]["status"], "alive");
    assert_eq!(v["targets"][0]["mac"].as_str().unwrap().len(), 17);
    assert_eq!(v["targets"][1]["status"], "unreachable");
}

/// Without -I, a target off the picked interface's subnet is an error rather
/// than a request sent on the wrong link.
#[test]
#[ignore = "needs unprivileged user namespaces; run with --ignored"]
fn netns_arp_targets_on_two_subnets() {
    if !netns_ok() {
        return;
    }
    let script = r#"
        ip link set lo up
        ip link add v0 type veth peer name v1 || exit 99
        ip link add w0 type veth peer name w1 || exit 99
        ip addr add 10.9.0.1/24 dev v0
        ip addr add 10.8.0.1/24 dev w0
        for l in v0 v1 w0 w1; do ip link set $l up; done
        "$1" --arp -t 100 -r 0 10.9.0.2 10.8.0.2
    "#;
    let o = in_netns(script);
    assert_eq!(o.status.code(), Some(4), "{}", stderr(&o));
    assert_eq!(stdout(&o), "");
    assert!(
        stderr(&o).contains("10.8.0.2 is not on the subnet of v0 (10.9.0.1/24)"),
        "{}",
        stderr(&o)
    );
}

/// A closed stdout (like `| head -1`) ends the run quietly instead of panicking.
#[test]
#[ignore = "needs unprivileged user namespaces; run with --ignored"]
fn netns_broken_pipe() {
    if !netns_ok() {
        return;
    }
    let o = in_netns(r#"ip link set lo up; "$1" -g 127.0.0.0/28 | head -1"#);
    assert_eq!(stdout(&o), "127.0.0.1 is alive\n", "{}", stderr(&o));
    assert!(!stderr(&o).contains("panicked"), "{}", stderr(&o));
}

/// -q hides the per-target lines and errors, like fping, but not -a/-u lists.
#[test]
#[ignore = "needs unprivileged user namespaces; run with --ignored"]
fn netns_quiet() {
    if !netns_ok() {
        return;
    }
    let args = "-t 50 -r 0 127.0.0.1 10.255.0.1 nohost.invalid";
    let o = in_netns(&format!(r#"ip link set lo up; "$1" -q {args}"#));
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
    assert_eq!(stdout(&o), "");
    let err = stderr(&o);
    assert!(!err.contains("nohost.invalid"), "{err}");
    assert!(!err.contains("error while sending"), "{err}");
    let o = in_netns(&format!(r#"ip link set lo up; "$1" -q -a {args}"#));
    assert_eq!(stdout(&o), "127.0.0.1\n");
    let o = in_netns(&format!(r#"ip link set lo up; "$1" -q -u {args}"#));
    assert_eq!(stdout(&o), "10.255.0.1\n");
}

/// With -a or -u, count mode prints no per-ping lines and the summary for
/// every target, like fping.
#[test]
#[ignore = "needs unprivileged user namespaces; run with --ignored"]
fn netns_count_mode_with_filters() {
    if !netns_ok() {
        return;
    }
    for filter in ["-a", "-u"] {
        let o = in_netns(&format!(
            r#"ip link set lo up; "$1" {filter} -c 2 -p 50 -t 50 127.0.0.1 10.255.0.1"#
        ));
        assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
        assert_eq!(stdout(&o), "", "{filter}");
        let err = stderr(&o);
        assert!(!err.contains("\n\n"), "{filter}: {err}");
        let summary: Vec<&str> = err.lines().filter(|l| l.contains("xmt/rcv")).collect();
        assert_eq!(summary.len(), 2, "{filter}: {err}");
        assert!(
            summary[0].starts_with("127.0.0.1  : xmt/rcv/%loss = 2/2/0%"),
            "{err}"
        );
        assert!(
            summary[1].starts_with("10.255.0.1 : xmt/rcv/%loss = 2/0/100%"),
            "{err}"
        );
    }
}

/// Write errors on stdout or stderr end the run with an error, not a panic.
#[test]
#[ignore = "needs unprivileged user namespaces; run with --ignored"]
fn netns_write_errors() {
    if !netns_ok() {
        return;
    }
    let o = in_netns(r#"ip link set lo up; "$1" 127.0.0.1 >/dev/full"#);
    assert_eq!(o.status.code(), Some(4), "{}", stderr(&o));
    assert!(
        stderr(&o).contains("fping-rs: writing output: "),
        "{}",
        stderr(&o)
    );
    assert!(!stderr(&o).contains("panicked"), "{}", stderr(&o));
    let o = in_netns(r#"ip link set lo up; "$1" -r 0 -t 50 10.255.0.1 2>/dev/full"#);
    assert_eq!(o.status.code(), Some(1));
    assert_eq!(stdout(&o), "10.255.0.1 is unreachable\n");
}

/// CAP_NET_RAW is only needed to open the sockets. Root in the namespace
/// starts with every capability; none are left once probing has started.
#[test]
#[ignore = "needs unprivileged user namespaces; run with --ignored"]
fn netns_capabilities_dropped_after_open() {
    if !netns_ok() {
        return;
    }
    for args in ["--raw -c 3 -p 200", "-c 3 -p 200"] {
        let o = in_netns(&format!(
            r#"ip link set lo up; "$1" -q {args} 127.0.0.1 & p=$!; sleep 0.3
               grep -E '^Cap(Eff|Prm)' /proc/$p/status; wait $p"#
        ));
        assert_eq!(o.status.code(), Some(0), "{args}: {}", stderr(&o));
        assert_eq!(
            stdout(&o),
            "CapPrm:\t0000000000000000\nCapEff:\t0000000000000000\n",
            "{args}"
        );
    }
}

/// Like fping, Ctrl-C ends the run early but still prints the results, the
/// per-target summary and -s, with the usual exit status.
#[test]
#[ignore = "needs unprivileged user namespaces; run with --ignored"]
fn netns_interrupt_prints_summary() {
    if !netns_ok() {
        return;
    }
    let o = in_netns(
        r#"ip link set lo up; "$1" -s -c 100 -p 200 127.0.0.1 10.255.0.1 & p=$!
           sleep 0.5; kill -INT $p; wait $p"#,
    );
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    let err = stderr(&o);
    assert!(
        err.contains("\n127.0.0.1  : xmt/rcv/%loss = 3/3/0%"),
        "{err}"
    );
    assert!(
        err.contains("\n10.255.0.1 : xmt/rcv/%loss = 3/0/100%"),
        "{err}"
    );
    assert!(err.contains("       2 targets\n"), "{err}");

    let o = in_netns(
        r#"ip link set lo up; "$1" -r 5 -t 5000 127.0.0.1 10.255.0.1 2>/dev/null & p=$!
           sleep 0.5; kill -INT $p; wait $p"#,
    );
    assert_eq!(o.status.code(), Some(1), "{}", stderr(&o));
    assert_eq!(
        stdout(&o),
        "127.0.0.1 is alive\n10.255.0.1 is unreachable\n"
    );
}

/// Like fping, SIGQUIT prints the counts since the last one without stopping.
#[test]
#[ignore = "needs unprivileged user namespaces; run with --ignored"]
fn netns_quit_prints_interim_stats() {
    if !netns_ok() {
        return;
    }
    let o = in_netns(
        r#"ip link set lo up; "$1" -q -c 6 -p 200 127.0.0.1 & p=$!
           sleep 0.5; kill -QUIT $p; sleep 0.4; kill -QUIT $p; wait $p"#,
    );
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let err = stderr(&o);
    let lines: Vec<&str> = err
        .lines()
        .filter(|l| !l.starts_with("fping-rs:"))
        .collect();
    assert_eq!(lines.len(), 5, "{err}");
    for i in [0, 2] {
        assert!(lines[i].starts_with('[') && lines[i].len() == 10, "{err}");
    }
    assert!(
        lines[1].starts_with("127.0.0.1 : xmt/rcv/%loss = 3/3/0%"),
        "{err}"
    );
    assert!(
        lines[3].starts_with("127.0.0.1 : xmt/rcv/%loss = 2/2/0%"),
        "{err}"
    );
    assert!(
        lines[4].starts_with("127.0.0.1 : xmt/rcv/%loss = 6/6/0%"),
        "{err}"
    );
}

/// -N changes the -Q reports only: SIGQUIT still prints the counts on
/// stderr, like fping.
#[test]
#[ignore = "needs unprivileged user namespaces; run with --ignored"]
fn netns_quit_with_netdata() {
    if !netns_ok() {
        return;
    }
    let o = in_netns(
        r#"ip link set lo up; "$1" -N -Q 10 -l -p 100 127.0.0.1 & p=$!
           sleep 0.35; kill -QUIT $p; sleep 0.2; kill -INT $p; wait $p"#,
    );
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert_eq!(stdout(&o), "");
    let err = stderr(&o);
    let lines: Vec<&str> = err
        .lines()
        .filter(|l| !l.starts_with("fping-rs:"))
        .collect();
    assert_eq!(lines.len(), 3, "{err}");
    assert!(lines[0].starts_with('[') && lines[0].len() == 10, "{err}");
    assert!(
        lines[1].starts_with("127.0.0.1 : xmt/rcv/%loss = "),
        "{err}"
    );
}

/// Names are looked up in parallel, but their errors keep the order the
/// targets were given in.
#[test]
fn lookups_keep_target_order() {
    let names: Vec<String> = (0..40).map(|i| format!("nohost{i}.invalid")).collect();
    let args: Vec<&str> = ["-r", "0", "-t", "50"]
        .into_iter()
        .chain(names.iter().map(String::as_str))
        .collect();
    let o = run(&args);
    assert_eq!(o.status.code(), Some(2), "{}", stderr(&o));
    let err = stderr(&o);
    let reported: Vec<&str> = err
        .lines()
        .filter_map(|l| l.split_once(": "))
        .map(|(n, _)| n)
        .collect();
    assert_eq!(reported, names);
}
