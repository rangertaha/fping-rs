// Side-by-side check against the original fping, if it is installed.
// Opt in with: cargo test --release --test compare -- --ignored

use std::os::unix::fs::PermissionsExt;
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
        out.contains("same: 0, known differences: 2, unexpected differences: 20"),
        "{out}"
    );
    assert_eq!(o.status.code(), Some(1), "{out}");
}
