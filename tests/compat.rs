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
