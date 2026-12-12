// Side-by-side check against the original fping, if it is installed.
// Opt in with: cargo test --release --test compare -- --ignored

use std::process::Command;

#[test]
#[ignore = "needs fping and unprivileged user namespaces; run with --ignored"]
fn matches_fping() {
    if Command::new("fping").arg("-v").output().is_err() {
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
