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
