//! Writes the man page and shell completions used by the packages.
//!
//! cargo run --example gen_assets -- target/assets

use std::path::PathBuf;

use clap::CommandFactory;
use clap_complete::Shell;

#[allow(dead_code)]
#[path = "../src/cli.rs"]
mod cli;

fn main() -> std::io::Result<()> {
    let dir = PathBuf::from(
        std::env::args()
            .nth(1)
            .unwrap_or_else(|| "target/assets".into()),
    );
    std::fs::create_dir_all(&dir)?;

    let cmd = cli::Cli::command();
    let mut man = Vec::new();
    clap_mangen::Man::new(cmd.clone()).render(&mut man)?;
    std::fs::write(dir.join("fping-rs.1"), man)?;

    for (shell, name) in [
        (Shell::Bash, "fping-rs.bash"),
        (Shell::Zsh, "_fping-rs"),
        (Shell::Fish, "fping-rs.fish"),
    ] {
        let mut out = Vec::new();
        clap_complete::generate(shell, &mut cmd.clone(), "fping-rs", &mut out);
        std::fs::write(dir.join(name), out)?;
    }
    println!("wrote man page and completions to {}", dir.display());
    Ok(())
}
