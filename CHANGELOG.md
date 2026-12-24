# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.1.1] - 2026-12-24

First release with packages. 0.1.0 was tagged, but its packages were never built. The features are
listed under 0.1.0 in the [changelog](https://github.com/rangertaha/fping-rs/blob/main/CHANGELOG.md).

### Changed

- `make` without a target lists the targets.

## [0.1.0] - 2026-12-15

### Added

- ICMP echo to many IPv4 and IPv6 hosts in parallel
- Unprivileged ICMP sockets, with raw sockets as a fallback
- ARP mode (`--arp`) for hosts on a local subnet
- Targets from arguments, CIDR blocks, start-end ranges, files and stdin
- Every fping 5.1 option: `-4`, `-6`, `-a`, `-A`, `-b`, `-B`, `-c`, `-C`, `-d`, `-D`, `-e`, `-f`, `-g`, `-H`, `-i`, `-I`, `-l`, `-m`, `-M`, `-n`, `-N`, `-o`, `-O`, `-p`, `-q`, `-Q`, `-r`, `-R`, `-s`, `-S`, `-t`, `-T` (ignored), `-u`, `-v`, `-x`, with fping's long spellings like `--retry`, `--unreach` and `--iface`
- `-k` (fwmark) and `--check-source` from newer fping versions; their other newer options stop with an error that names them
- `-v` prints the version like fping does
- `-q` hides per-target lines, per-ping results and errors, like fping
- Count mode prints a line for each ping that times out, like fping
- Count mode waits up to the `-p` period (at most 2000 ms) for replies unless `-t` is given, like fping
- JSON output with `--json`
- fping style exit codes
- Man page and bash, zsh and fish completions
- Debian and RPM packages for x86_64 and aarch64 that set CAP_NET_RAW on install, with a static musl binary so they install on any glibc version
- Capabilities are dropped as soon as the sockets are open
- Ctrl-C prints the results and summaries so far, and SIGQUIT prints interim counts, like fping
- ICMP errors about a ping, like host unreachable, are printed to stderr like
  fping does, from ping sockets (through IP_RECVERR) and raw sockets, for IPv4
  and IPv6. `-q` hides them.
- `-s` counts them on an "other ICMP received" line, and `--json` as
  `other_icmp` in the summary.
- Duplicate replies are printed to stderr like fping prints them, "duplicate
  for [0]", in every mode. `-s` counts them in "replies received" like fping,
  and `--json` as `duplicates` in the summary.

### Changed

- Names, and reverse names for `-n` and `-d`, are looked up 16 at a time
  instead of one after another. Output and error messages keep the order the
  targets were given in.

### Fixed

- An option given more than once takes the last value, like fping, instead
  of stopping with an error.
- Unreachable hosts are listed at the end in the order given, after the
  alive ones, like fping, instead of as each one times out.
- `-A -n` shows a target given as a name as "name (address)", like fping,
  instead of only the address.
- `-x` prints nothing and the exit code is 2 when no target resolves, like
  fping, instead of "Not enough hosts reachable" and 1.
- `-4` and `-6` are passed to the resolver like fping does, so names resolve
  and fail the same way, with the resolver's error messages.
- Ctrl-C in count and loop mode leaves the pings still waiting for a reply
  out of the summaries, like fping, instead of counting them as lost.
- SIGQUIT prints the interim counts on stderr with `-N` too, like fping,
  instead of netdata text.
- Name lookup errors are worded like fping's in the static musl build too,
  for example "Name or service not known" instead of "Name does not
  resolve".
- Replies that come back after their ping timed out are counted in the `-s`
  "replies received" line like fping, and as `late` in `--json`.
- An empty target list from a file or stdin exits with 1 and no output, like
  fping, instead of a usage error and 3.
- `-l` with `-a` or `-u` prints the per-ping lines like fping, instead of
  nothing until Ctrl-C.

[Unreleased]: https://github.com/rangertaha/fping-rs/compare/v0.1.1...HEAD
[0.1.1]: https://github.com/rangertaha/fping-rs/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/rangertaha/fping-rs/releases/tag/v0.1.0
