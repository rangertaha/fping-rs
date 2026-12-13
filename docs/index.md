# fping-rs

[![Build](https://github.com/rangertaha/fping-rs/actions/workflows/release.yml/badge.svg)](https://github.com/rangertaha/fping-rs/actions/workflows/release.yml) [![Coverage](https://img.shields.io/endpoint?url=https://rangertaha.github.io/fping-rs/coverage.json)](https://rangertaha.github.io/fping-rs/) [![Release](https://img.shields.io/github/v/release/rangertaha/fping-rs)](https://github.com/rangertaha/fping-rs/releases/latest) [![crates.io](https://img.shields.io/crates/v/fping-rs.svg)](https://crates.io/crates/fping-rs) [![Docs](https://img.shields.io/badge/docs-site-blue.svg)](https://rangertaha.github.io/fping-rs/) [![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](https://github.com/rangertaha/fping-rs/blob/main/LICENSE) [![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org) [![Dependencies](https://deps.rs/repo/github/rangertaha/fping-rs/status.svg)](https://deps.rs/repo/github/rangertaha/fping-rs) [![Downloads](https://img.shields.io/github/downloads/rangertaha/fping-rs/total)](https://github.com/rangertaha/fping-rs/releases) [![Stars](https://img.shields.io/github/stars/rangertaha/fping-rs)](https://github.com/rangertaha/fping-rs/stargazers)

A Rust rewrite of fping and arping. Pings many hosts in parallel with ICMP echo or ARP.

* IPv4 and IPv6 ICMP echo, many targets at once
* Uses unprivileged ICMP sockets when the system allows it, raw sockets otherwise
* ARP mode for hosts on a local subnet
* Targets from arguments, CIDR blocks, start-end ranges, a file or stdin
* Takes every fping 5.1 option, with fping style output and exit codes
* JSON output

Only ping hosts and networks you own or are allowed to test.

![fping-rs -c 3](images/usage.png)

Source, issues and releases: <https://github.com/rangertaha/fping-rs>
