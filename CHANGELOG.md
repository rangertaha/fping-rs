# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.0] - 2026-12-12

### Added

- ICMP echo to many IPv4 and IPv6 hosts in parallel
- Unprivileged ICMP sockets, with raw sockets as a fallback
- ARP mode (`--arp`, `-I`) for hosts on a local subnet
- Targets from arguments, CIDR blocks, start-end ranges, files and stdin
- Options `-c`, `-p`, `-t`, `-r`, `-B`, `-i`, `-b`, `-a`, `-u`, `-s`, `-e`, `-q`, `-A`, `-4`, `-6`
- `-q` hides per-target lines, per-ping results and errors, like fping
- Count mode prints a line for each ping that times out, like fping
- Count mode waits up to the `-p` period (at most 2000 ms) for replies unless `-t` is given, like fping
- JSON output with `--json`
- fping style exit codes
- Man page and bash, zsh and fish completions
- Debian and RPM packages that set CAP_NET_RAW on install
- Capabilities are dropped as soon as the sockets are open
- Ctrl-C prints the results and summaries so far, and SIGQUIT prints interim counts, like fping

[Unreleased]: https://github.com/rangertaha/fping-rs/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/rangertaha/fping-rs/releases/tag/v0.1.0
