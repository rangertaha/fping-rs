// Tests for fping 5.1 command line compatibility. Like tests/cli.rs they
// only send packets to loopback addresses.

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

/// stderr without the note printed when falling back to raw sockets.
fn errors(o: &Output) -> String {
    stderr(o)
        .lines()
        .filter(|l| !l.starts_with("fping-rs: unprivileged"))
        .map(|l| format!("{l}\n"))
        .collect()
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

/// -v prints the version like fping does ("fping: Version 5.1").
#[test]
fn version_like_fping() {
    for flag in ["-v", "--version", "-V"] {
        let o = run(&[flag]);
        assert_eq!(o.status.code(), Some(0), "{flag}");
        assert_eq!(
            stdout(&o),
            format!("fping-rs: Version {}\n", env!("CARGO_PKG_VERSION")),
            "{flag}"
        );
    }
}

/// fping's long spellings and the ignored -T are accepted.
#[test]
fn fping_spellings() {
    if !icmp_ok() {
        return;
    }
    for args in [
        &["--retry", "0", "127.0.0.1"][..],
        &["--retry=1", "127.0.0.1"],
        &["-T", "5", "127.0.0.1"],
        &["-T5", "127.0.0.1"],
    ] {
        let o = run(args);
        assert_eq!(o.status.code(), Some(0), "{args:?}: {}", stderr(&o));
        assert_eq!(stdout(&o), "127.0.0.1 is alive\n", "{args:?}");
    }
    let o = run(&["--unreach", "-r", "0", "127.0.0.1"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert_eq!(stdout(&o), "");
}

fn ipv6_loopback() -> bool {
    std::fs::read_to_string("/proc/net/if_inet6")
        .map(|s| {
            s.lines()
                .any(|l| l.starts_with("00000000000000000000000000000001"))
        })
        .unwrap_or(false)
}

/// -I binds the ICMP sockets to an interface, as in fping.
#[test]
fn bind_to_interface() {
    if !icmp_ok() {
        return;
    }
    for flag in ["-I", "--iface", "--interface"] {
        let o = run(&[flag, "lo", "-r", "0", "127.0.0.1"]);
        assert_eq!(o.status.code(), Some(0), "{flag}: {}", stderr(&o));
        assert_eq!(stdout(&o), "127.0.0.1 is alive\n");
    }
    let o = run(&["-I", "nosuch0", "127.0.0.1"]);
    assert_eq!(o.status.code(), Some(4), "{}", stderr(&o));
    assert!(errors(&o).contains("nosuch0"), "{}", stderr(&o));
    assert_eq!(stdout(&o), "");
}

/// -S sets the source address of the sockets of its family only.
#[test]
fn source_address() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["-S", "127.0.0.1", "-r", "0", "127.0.0.1"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert_eq!(stdout(&o), "127.0.0.1 is alive\n");

    let o = run(&["--src", "192.0.2.77", "127.0.0.1"]);
    assert_eq!(o.status.code(), Some(4), "{}", stderr(&o));
    assert!(
        errors(&o).contains("cannot bind source address 192.0.2.77"),
        "{}",
        stderr(&o)
    );

    let o = run(&["-S", "nope", "127.0.0.1"]);
    assert_eq!(o.status.code(), Some(3), "{}", stderr(&o));

    if ipv6_loopback() {
        let o = run(&["-S", "::1", "-r", "0", "127.0.0.1", "::1"]);
        assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
        assert_eq!(stdout(&o), "127.0.0.1 is alive\n::1 is alive\n");
    }
}

/// -H, -O, -M and -R change the packets, not the output.
#[test]
fn packet_options() {
    if !icmp_ok() {
        return;
    }
    for (args, bytes) in [
        (&["-H", "5"][..], 64),
        (&["--ttl", "255"], 64),
        (&["-O", "0x10"], 64),
        (&["--tos", "16"], 64),
        (&["-M", "-b", "2000"], 2008),
        (&["--dontfrag"], 64),
        (&["-R", "-b", "4"], 12),
        (&["--random"], 64),
    ] {
        let o = run(&[args, &["-c", "1", "127.0.0.1"]].concat());
        assert_eq!(o.status.code(), Some(0), "{args:?}: {}", stderr(&o));
        assert!(
            stdout(&o).starts_with(&format!("127.0.0.1 : [0], {bytes} bytes, ")),
            "{args:?}: {}",
            stdout(&o)
        );
    }
}

/// Out of range values are usage errors, and the socket options make no
/// sense for ARP.
#[test]
fn packet_option_errors_exit_3() {
    for args in [
        &["-H", "0"][..],
        &["-H", "256"],
        &["-O", "256"],
        &["-O", "0x100"],
        &["-O", "zz"],
        &["-k", "x"],
        &["--arp", "-S", "10.0.0.1"],
        &["--arp", "-H", "5"],
        &["--arp", "-R"],
    ] {
        let o = run(&[args, &["127.0.0.1"]].concat());
        assert_eq!(o.status.code(), Some(3), "{args:?}: {}", stderr(&o));
        assert_eq!(stdout(&o), "", "{args:?}");
    }
}

/// -k needs CAP_NET_ADMIN. Without it the error names the option.
#[test]
fn fwmark() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["-k", "7", "-r", "0", "127.0.0.1"]);
    match o.status.code() {
        Some(0) => assert_eq!(stdout(&o), "127.0.0.1 is alive\n"),
        Some(4) => assert!(errors(&o).contains("fwmark 7"), "{}", stderr(&o)),
        c => panic!("exit {c:?}: {}", stderr(&o)),
    }
}

/// Starts the binary, waits, sends SIGINT and returns what it printed.
fn interrupted(args: &[&str], after_ms: u64) -> Output {
    let child = Command::new(BIN)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(after_ms));
    // SAFETY: the pid is our own child, still running.
    unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGINT) };
    child.wait_with_output().unwrap()
}

/// Lines with every number replaced by N.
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

/// -l pings until interrupted, then prints the summary like count mode.
#[test]
fn loop_mode() {
    if !icmp_ok() {
        return;
    }
    let o = interrupted(&["-l", "-p", "100", "127.0.0.1"], 450);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let out = stdout(&o);
    let lines: Vec<&str> = out.lines().collect();
    assert!(lines.len() >= 3, "{out}");
    for (i, l) in lines.iter().enumerate() {
        assert!(
            l.starts_with(&format!("127.0.0.1 : [{i}], 64 bytes, ")),
            "{l}"
        );
    }
    assert_eq!(
        shape(&errors(&o)),
        "\nN : xmt/rcv/%loss = N/N/N%, min/avg/max = N/N/N\n"
    );

    let o = interrupted(&["--loop", "-q", "-p", "100", "127.0.0.1"], 250);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert_eq!(stdout(&o), "");
    assert_eq!(
        shape(&errors(&o)),
        "N : xmt/rcv/%loss = N/N/N%, min/avg/max = N/N/N\n"
    );
}

#[test]
fn loop_conflicts_with_count() {
    for args in [&["-l", "-c", "2"][..], &["-l", "-C", "2"]] {
        let o = run(&[args, &["127.0.0.1"]].concat());
        assert_eq!(o.status.code(), Some(3), "{args:?}: {}", stderr(&o));
    }
}

/// -C prints the per-ping lines like -c, then each target's times in one line.
#[test]
fn verbose_count() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["-C", "3", "-p", "50", "127.0.0.1", "127.0.0.2"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert_eq!(stdout(&o).lines().count(), 6, "{}", stdout(&o));
    assert_eq!(shape(&errors(&o)), "\nN : N N N\nN : N N N\n");

    // -q drops the per-ping lines and the blank line; -c along with -C
    // still gives the -C summary, like fping.
    for args in [&["-q", "--vcount", "2"][..], &["-c", "2", "-C", "2", "-q"]] {
        let o = run(&[args, &["-p", "50", "127.0.0.1"]].concat());
        assert_eq!(o.status.code(), Some(0), "{args:?}: {}", stderr(&o));
        assert_eq!(stdout(&o), "", "{args:?}");
        assert_eq!(shape(&errors(&o)), "N : N N\n", "{args:?}");
    }

    // Interrupted, it shows the pings sent so far.
    let o = interrupted(&["-C", "50", "-q", "-p", "100", "127.0.0.1"], 350);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let err = errors(&o);
    let times = err
        .trim_end()
        .split(" : ")
        .nth(1)
        .unwrap_or("")
        .split(' ')
        .count();
    assert!((3..=5).contains(&times), "{err}");
}

/// -o adds the outage time to the count mode summary, but not to -C's.
#[test]
fn outage() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["-o", "-q", "-c", "2", "-p", "50", "127.0.0.1"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert_eq!(
        shape(&errors(&o)),
        "N : xmt/rcv/%loss = N/N/N%, outage(ms) = N, min/avg/max = N/N/N\n"
    );
    assert!(errors(&o).contains(", outage(ms) = 0, "), "{}", stderr(&o));

    let o = run(&["--outage", "-q", "-C", "2", "-p", "50", "127.0.0.1"]);
    assert_eq!(shape(&errors(&o)), "N : N N\n");

    // Nothing to add in the default mode.
    let o = run(&["-o", "-r", "0", "127.0.0.1"]);
    assert_eq!(stdout(&o), "127.0.0.1 is alive\n");
    assert_eq!(errors(&o), "");
}

/// -D puts a Unix timestamp in front of the per-ping lines only.
#[test]
fn timestamps() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["-D", "-c", "2", "-p", "50", "127.0.0.1"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let out = stdout(&o);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs_f64();
    for (i, l) in out.lines().enumerate() {
        let (stamp, rest) = l.split_once("] ").expect(l);
        let stamp = stamp.strip_prefix('[').expect(l);
        assert_eq!(stamp.split('.').nth(1).map(str::len), Some(5), "{l}");
        let t: f64 = stamp.parse().expect(l);
        assert!((now - t).abs() < 60.0, "{l}");
        assert!(
            rest.starts_with(&format!("127.0.0.1 : [{i}], 64 bytes, ")),
            "{l}"
        );
    }
    assert_eq!(out.lines().count(), 2);
    assert_eq!(
        shape(&errors(&o)),
        "\nN : xmt/rcv/%loss = N/N/N%, min/avg/max = N/N/N\n"
    );

    let o = run(&["--timestamp", "-r", "0", "127.0.0.1"]);
    assert_eq!(stdout(&o), "127.0.0.1 is alive\n");
}

/// -Q is -q plus the interim counts, every SECS seconds, in count and
/// loop modes.
#[test]
fn interval_summaries() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["-Q", "0.25", "-c", "6", "-p", "100", "127.0.0.1"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert_eq!(stdout(&o), "");
    let err = errors(&o);
    let lines: Vec<&str> = err.lines().collect();
    let reports = lines.iter().filter(|l| l.starts_with('[')).count();
    assert!((1..=3).contains(&reports), "{err}");
    for l in &lines {
        let s = shape(l);
        assert!(
            s == "[N:N:N]" || s == "N : xmt/rcv/%loss = N/N/N%, min/avg/max = N/N/N",
            "{err}"
        );
    }
    assert!(lines[0].starts_with('['), "{err}");
    assert!(
        lines.last().unwrap().contains("xmt/rcv/%loss = 6/6/0%"),
        "{err}"
    );

    // -Q 0 and the default mode: just quiet.
    for args in [&["-Q", "0", "-c", "2", "-p", "50"][..], &["--squiet", "1"]] {
        let o = run(&[args, &["127.0.0.1", "nohost.invalid"]].concat());
        assert_eq!(stdout(&o), "", "{args:?}");
        assert!(!errors(&o).contains('['), "{args:?}: {}", stderr(&o));
        assert!(!errors(&o).contains("nohost"), "{args:?}: {}", stderr(&o));
    }

    for bad in ["x", "-1", "nan", "inf"] {
        let o = run(&["-Q", bad, "127.0.0.1"]);
        assert_eq!(o.status.code(), Some(3), "{bad}: {}", stderr(&o));
    }
}

/// -N with -Q prints the interim counts as netdata charts on stdout.
#[test]
fn netdata() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["-N", "-Q", "0.2", "-c", "5", "-p", "100", "127.0.0.1"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let out = stdout(&o);
    let head: Vec<&str> = out.lines().take(23).collect();
    let want = [
        "CHART fping.127_0_0_1_packets '' 'FPing Packets for host 127.0.0.1' packets '127.0.0.1' fping.packets line 110020 0",
        "DIMENSION xmt sent absolute 1 1",
        "DIMENSION rcv received absolute 1 1",
        "BEGIN fping.127_0_0_1_packets",
        "SET xmt = N",
        "SET rcv = N",
        "END",
        "CHART fping.127_0_0_1_quality '' 'FPing Quality for host 127.0.0.1' percentage '127.0.0.1' fping.quality area 110010 0",
        "DIMENSION returned '' absolute 1 1",
        "BEGIN fping.127_0_0_1_quality",
        "SET returned = 100",
        "END",
        "CHART fping.127_0_0_1_latency '' 'FPing Latency for host 127.0.0.1' ms '127.0.0.1' fping.latency area 110000 0",
        "DIMENSION min minimum absolute 1 1000000",
        "DIMENSION max maximum absolute 1 1000000",
        "DIMENSION avg average absolute 1 1000000",
        "BEGIN fping.127_0_0_1_latency",
        "SET min = N",
        "SET avg = N",
        "SET max = N",
        "END",
        "BEGIN fping.127_0_0_1_packets",
        "SET xmt = N",
    ];
    for (got, want) in head.iter().zip(want) {
        if want.ends_with("= N") {
            assert_eq!(shape(got), want, "{out}");
        } else {
            assert_eq!(*got, want, "{out}");
        }
    }
    assert_eq!(head.len(), want.len(), "{out}");
    // The charts are defined once.
    assert_eq!(out.matches("CHART ").count(), 3, "{out}");
    assert_eq!(
        shape(&errors(&o)),
        "N : xmt/rcv/%loss = N/N/N%, min/avg/max = N/N/N\n"
    );

    // Without -Q, -N changes nothing, as in fping.
    let o = run(&["-N", "-c", "1", "127.0.0.1"]);
    assert!(
        stdout(&o).starts_with("127.0.0.1 : [0], 64 bytes"),
        "{}",
        stdout(&o)
    );
}

/// -x reports whether at least N targets are alive and sets the exit code.
#[test]
fn reachable_threshold() {
    if !icmp_ok() {
        return;
    }
    let cases: [(&[&str], i32, &str); 5] = [
        (
            &["-x", "1", "127.0.0.1", "127.0.0.2"],
            0,
            "Enough hosts reachable (required: 1, reachable: 2)\n",
        ),
        (
            &["--reachable", "3", "127.0.0.1", "127.0.0.2"],
            1,
            "Not enough hosts reachable (required: 3, reachable: 2)\n",
        ),
        (
            &["-x", "1", "-a", "127.0.0.1"],
            0,
            "127.0.0.1\nEnough hosts reachable (required: 1, reachable: 1)\n",
        ),
        (
            &["-x", "1", "127.0.0.1", "nohost.invalid"],
            0,
            "Enough hosts reachable (required: 1, reachable: 1)\n",
        ),
        (
            &["-x", "1", "-c", "2", "-p", "50", "127.0.0.1"],
            0,
            "Enough hosts reachable (required: 1, reachable: 1)\n",
        ),
    ];
    for (args, code, want) in cases {
        let o = run(&[args, &["-r", "0"]].concat());
        assert_eq!(o.status.code(), Some(code), "{args:?}: {}", stderr(&o));
        assert_eq!(stdout(&o), want, "{args:?}");
    }
    // The resolver error is still shown, and the count mode summary has no
    // blank line in front since there were no per-ping lines.
    let o = run(&["-x", "1", "-r", "0", "127.0.0.1", "nohost.invalid"]);
    assert!(errors(&o).starts_with("nohost.invalid: "), "{}", stderr(&o));
    let o = run(&["-x", "1", "-c", "1", "127.0.0.1"]);
    assert_eq!(
        shape(&errors(&o)),
        "N : xmt/rcv/%loss = N/N/N%, min/avg/max = N/N/N\n"
    );

    let o = run(&["-x", "0", "127.0.0.1"]);
    assert_eq!(o.status.code(), Some(3), "{}", stderr(&o));
}

/// The first name /etc/hosts gives 127.0.0.1, if any. Reverse lookups of it
/// don't need DNS.
fn loopback_name() -> Option<String> {
    let hosts = std::fs::read_to_string("/etc/hosts").ok()?;
    hosts.lines().find_map(|l| {
        let mut words = l.split('#').next()?.split_whitespace();
        (words.next()? == "127.0.0.1").then(|| words.next().map(str::to_string))?
    })
}

/// -n shows names for address targets, -d for every target, and with -A
/// both the name and the address.
#[test]
fn reverse_names() {
    if !icmp_ok() {
        return;
    }
    let Some(name) = loopback_name() else {
        eprintln!("skipping: 127.0.0.1 has no name in /etc/hosts");
        return;
    };
    let cases: [(&[&str], String); 6] = [
        (&["-n", "127.0.0.1"], format!("{name} is alive\n")),
        (
            &["--name", "-A", "127.0.0.1"],
            format!("{name} (127.0.0.1) is alive\n"),
        ),
        (&["--rdns", "127.0.0.1"], format!("{name} is alive\n")),
        (
            &["-d", "-A", "-4", "localhost"],
            format!("{name} (127.0.0.1) is alive\n"),
        ),
        // -n leaves names alone, and -A adds the address.
        (
            &["-n", "-4", "localhost"],
            "localhost is alive\n".to_string(),
        ),
        (
            &["-n", "-A", "-4", "localhost"],
            "localhost (127.0.0.1) is alive\n".to_string(),
        ),
    ];
    for (args, want) in cases {
        let o = run(&[args, &["-r", "0"]].concat());
        assert_eq!(o.status.code(), Some(0), "{args:?}: {}", stderr(&o));
        assert_eq!(stdout(&o), want, "{args:?}");
    }
    let o = run(&["-d", "-c", "1", "127.0.0.1"]);
    assert!(
        stdout(&o).starts_with(&format!("{name} : [0], 64 bytes")),
        "{}",
        stdout(&o)
    );

    let o = run(&["-d", "-n", "127.0.0.1"]);
    assert_eq!(o.status.code(), Some(3), "{}", stderr(&o));
}

/// -m pings every address a name resolves to, each once.
#[test]
fn all_addresses() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["-m", "-A", "-4", "-r", "0", "localhost"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert_eq!(stdout(&o), "127.0.0.1 is alive\n");

    let o = run(&["--all", "-A", "-r", "0", "localhost", "127.0.0.1"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let out = stdout(&o);
    let mut lines: Vec<&str> = out.lines().collect();
    lines.sort();
    let mut want = vec!["127.0.0.1 is alive", "127.0.0.1 is alive"];
    if ipv6_loopback() && out.contains("::1") {
        want.push("::1 is alive");
    }
    want.sort();
    assert_eq!(lines, want);
}

/// Options newer fping versions added are refused with an error that names
/// them, not a generic parse error.
#[test]
fn newer_fping_options_named() {
    for (args, name) in [
        (&["--print-ttl"][..], "--print-ttl"),
        (&["--print-tos"], "--print-tos"),
        (&["--icmp-timestamp"], "--icmp-timestamp"),
        (&["--seqmap-timeout", "100"], "--seqmap-timeout"),
        (&["--seqmap-timeout=100"], "--seqmap-timeout"),
        (&["-X", "1"], "-X"),
        (&["--fast-reachable=1"], "-X"),
        (&["--timestamp-format", "iso"], "--timestamp-format"),
        (&["-J"], "-J"),
    ] {
        let o = run(&[args, &["127.0.0.1"]].concat());
        assert_eq!(o.status.code(), Some(3), "{args:?}: {}", stderr(&o));
        let e = stderr(&o);
        assert!(
            e.contains(name) && e.contains("not supported"),
            "{args:?}: {e}"
        );
        assert_eq!(stdout(&o), "", "{args:?}");
    }
}

/// --check-source is what fping-rs always does: replies from another
/// address than the target's are ignored.
#[test]
fn check_source_accepted() {
    if !icmp_ok() {
        return;
    }
    let o = run(&["--check-source", "-r", "0", "127.0.0.1"]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    assert_eq!(stdout(&o), "127.0.0.1 is alive\n");
}

/// With --json, -x still sets the exit code but prints nothing besides the
/// JSON document.
#[test]
fn reachable_threshold_json() {
    if !icmp_ok() {
        return;
    }
    for (n, code) in [("1", 0), ("2", 1)] {
        let o = run(&["--json", "-x", n, "-r", "0", "127.0.0.1"]);
        assert_eq!(o.status.code(), Some(code), "{}", stderr(&o));
        let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
        assert_eq!(v["summary"]["alive"], 1);
    }
}

/// -N doesn't put netdata text into --json output.
#[test]
fn netdata_json() {
    if !icmp_ok() {
        return;
    }
    let o = run(&[
        "--json",
        "-N",
        "-Q",
        "0.1",
        "-c",
        "3",
        "-p",
        "100",
        "127.0.0.1",
    ]);
    assert_eq!(o.status.code(), Some(0), "{}", stderr(&o));
    let v: serde_json::Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(v["summary"]["received"], 3);
}
