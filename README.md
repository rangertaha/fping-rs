# fping-rs

[![Build](https://github.com/rangertaha/fping-rs/actions/workflows/release.yml/badge.svg)](https://github.com/rangertaha/fping-rs/actions/workflows/release.yml) [![Coverage](https://img.shields.io/endpoint?url=https://rangertaha.github.io/fping-rs/coverage.json)](https://rangertaha.github.io/fping-rs/) [![Release](https://img.shields.io/github/v/release/rangertaha/fping-rs)](https://github.com/rangertaha/fping-rs/releases/latest) [![crates.io](https://img.shields.io/crates/v/fping-rs.svg)](https://crates.io/crates/fping-rs) [![Docs](https://img.shields.io/badge/docs-site-blue.svg)](https://rangertaha.github.io/fping-rs/) [![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE) [![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org) [![Dependencies](https://deps.rs/repo/github/rangertaha/fping-rs/status.svg)](https://deps.rs/repo/github/rangertaha/fping-rs) [![Downloads](https://img.shields.io/github/downloads/rangertaha/fping-rs/total)](https://github.com/rangertaha/fping-rs/releases) [![Stars](https://img.shields.io/github/stars/rangertaha/fping-rs)](https://github.com/rangertaha/fping-rs/stargazers)

A Rust rewrite of fping and arping. Pings many hosts in parallel with ICMP echo or ARP.

* IPv4 and IPv6 ICMP echo, many targets at once
* Uses unprivileged ICMP sockets when the system allows it, raw sockets otherwise
* ARP mode for hosts on a local subnet
* Targets from arguments, CIDR blocks, start-end ranges, a file or stdin
* fping style options, output and exit codes
* JSON output

Only ping hosts and networks you own or are allowed to test.

![fping-rs -c 3](docs/images/usage.png)

## Requirements

* Linux
* [Rust](https://www.rust-lang.org/tools/install) 1.88 or newer to build it

ICMP mode works without root if your group is allowed to open ICMP datagram sockets. Most distros allow all groups by default. Check with:

```bash
sysctl net.ipv4.ping_group_range
```

If it says `1 0`, nobody is allowed. Either allow all groups:

```bash
sudo sysctl -w net.ipv4.ping_group_range="0 2147483647"
```

or give the binary CAP_NET_RAW so it can use raw sockets (the .deb and .rpm packages do this on install):

```bash
sudo setcap cap_net_raw+ep /usr/bin/fping-rs
```

ARP mode always needs CAP_NET_RAW (or root), because it uses a packet socket.

## Installation

From the [Releases](https://github.com/rangertaha/fping-rs/releases) page, install the .deb or .rpm. Both run `setcap cap_net_raw+ep /usr/bin/fping-rs` after install if `setcap` is available.

```bash
sudo apt install ./fping-rs_0.1.0-1_amd64.deb
sudo dnf install ./fping-rs-0.1.0-1.x86_64.rpm
```

There's also a static x86_64 musl build in a tarball with the man page and completions.

With cargo:

```bash
cargo install fping-rs --locked
```

From source:

```bash
git clone https://github.com/rangertaha/fping-rs
cd fping-rs
make build          # target/release/fping-rs
make deb rpm        # packages, needs cargo-deb and cargo-generate-rpm
```

## Usage

Check if hosts are alive. Names, addresses, CIDR blocks and ranges can be mixed.

```
$ fping-rs 127.0.0.1 ::1 localhost
127.0.0.1 is alive
::1 is alive
localhost is alive

$ fping-rs -e -g 127.0.0.0/30
127.0.0.1 is alive (0.008 ms)
127.0.0.2 is alive (0.010 ms)
```

Ranges can be written as `127.0.0.1-127.0.0.9`, `127.0.0.1-9`, or with `-g 127.0.0.1 127.0.0.9`. Use `-f FILE` (or `-f -`) to read targets one per line. With no targets and stdin not a terminal, targets are read from stdin.

Unreachable hosts are printed after the retries run out. This one was run in a network namespace where 192.0.2.0/24 goes nowhere:

```
$ fping-rs -t 100 -r 1 127.0.0.1 192.0.2.1
127.0.0.1 is alive
192.0.2.1 is unreachable
$ echo $?
1
```

`-a` and `-u` print only the alive or unreachable names, one per line. In count mode they hide the per-ping lines instead, like fping.

```
$ fping-rs -u -t 100 -r 1 127.0.0.1 192.0.2.1 192.0.2.2
192.0.2.1
192.0.2.2
```

Count mode sends `-c` pings to each target, `-p` ms apart, and prints the per-target summary to stderr. Like fping, it waits up to the `-p` period (at most 2000 ms) for each reply unless `-t` is given.

```
$ fping-rs -c 3 127.0.0.1 ::1
127.0.0.1 : [0], 64 bytes, 0.008 ms (0.008 avg, 0% loss)
::1       : [0], 64 bytes, 0.009 ms (0.009 avg, 0% loss)
127.0.0.1 : [1], 64 bytes, 0.009 ms (0.009 avg, 0% loss)
::1       : [1], 64 bytes, 0.008 ms (0.009 avg, 0% loss)
127.0.0.1 : [2], 64 bytes, 0.010 ms (0.009 avg, 0% loss)
::1       : [2], 64 bytes, 0.008 ms (0.008 avg, 0% loss)

127.0.0.1 : xmt/rcv/%loss = 3/3/0%, min/avg/max = 0.008/0.009/0.010
::1       : xmt/rcv/%loss = 3/3/0%, min/avg/max = 0.008/0.008/0.009
```

`-s` prints totals to stderr when done.

![fping-rs -s -e](docs/images/summary.png)

`--json` prints one JSON document to stdout when done. The `format` field changes only if the layout changes in a way that breaks readers.

```
$ fping-rs --json -c 2 -p 100 127.0.0.1
{
  "format": 1,
  "mode": "icmp",
  "summary": {
    "alive": 1,
    "elapsed_ms": 101.34,
    "received": 2,
    "rtt_ms": {
      "avg": 0.009,
      "max": 0.01,
      "min": 0.009
    },
    "sent": 2,
    "targets": 1,
    "timeouts": 0,
    "unknown": 0,
    "unreachable": 0
  },
  "targets": [
    {
      "address": "127.0.0.1",
      "loss_pct": 0,
      "received": 2,
      "rtt_ms": {
        "avg": 0.009,
        "max": 0.01,
        "min": 0.009
      },
      "sent": 2,
      "status": "alive",
      "target": "127.0.0.1"
    }
  ]
}
```

ARP mode sends ARP requests on the interface whose subnet holds the target, or the one given with `-I`. Without `-I` all targets have to be on that one subnet. I've only tested it inside network namespaces with a veth pair (no root needed for that), not on a real LAN:

```
$ fping-rs --arp -e 10.9.0.2 10.9.0.77
fping-rs: ARP on v0 (10.9.0.1)
10.9.0.2 is alive [a2:a2:e3:8e:f7:d8] (0.018 ms)
10.9.0.77 is unreachable
```

Without CAP_NET_RAW it stops with an error:

```
$ fping-rs --arp 127.0.0.1
fping-rs: ARP mode needs a packet socket, which needs CAP_NET_RAW (Operation not permitted (os error 1)). Run as root or: sudo setcap cap_net_raw+ep /usr/bin/fping-rs
```

Run `fping-rs --help` or `man fping-rs` for all options. Errors go to stderr, results to stdout. There's no color output, so `NO_COLOR` has nothing to turn off apart from the help text.

Like fping, Ctrl-C stops the run early and still prints the results, the count mode summary and `-s`, and SIGQUIT (`Ctrl-\`) prints the counts for each target since the last one without stopping.

Exit codes:

* 0 all targets alive
* 1 some targets unreachable
* 2 a name or address could not be resolved
* 3 invalid arguments
* 4 system error (sockets, files)

## Compared with fping

`scripts/compare.sh` (or `make compare`) runs fping 5.1 and fping-rs with the same arguments and compares stdout, stderr and exit codes, with timings masked. It runs both inside a throwaway network namespace, so only loopback and TEST-NET-1 (routed to a dummy interface) are used. Last run: 20 cases the same, 2 known differences.

```
127.0.0.1 ::1 localhost                          exit 0/0  same
-e 127.0.0.1                                     exit 0/0  same
-A localhost                                     exit 0/0  same
-g 127.0.0.0/30                                  exit 0/0  same
-g 127.0.0.1 127.0.0.4                           exit 0/0  same
-f hosts                                         exit 0/0  same
-a -t 50 -r 0 127.0.0.1 192.0.2.1                exit 1/1  same
-u -t 50 -r 0 127.0.0.1 192.0.2.1                exit 1/1  same
-t 50 -r 1 127.0.0.1 192.0.2.1                   exit 1/1  same
-r 3 127.0.0.1 10.255.0.1                        exit 1/1  same
-r 0 -u 127.0.0.1 10.255.0.1                     exit 1/1  same
-c 1 -t 50 127.0.0.1 10.255.0.1                  exit 1/1  same
-c 3 -p 100 127.0.0.1 ::1                        exit 0/0  same
-c 2 -p 100 -t 100 127.0.0.1 192.0.2.1           exit 1/1  same
-q -c 2 -p 100 -t 100 127.0.0.1 192.0.2.1        exit 1/1  same
-q -t 50 -r 0 127.0.0.1 192.0.2.1 nohost.invalid exit 2/2  same
-a -c 2 -p 100 -t 100 127.0.0.1 192.0.2.1        exit 1/1  same
-4 ::1                                           exit 2/2  same
-6 127.0.0.1                                     exit 2/2  same
-s -r 0 -t 50 127.0.0.1 192.0.2.1                exit 1/1  differs (known)
-c 0 127.0.0.1                                   exit 1/3  differs (known)
-t 50 -r 0 127.0.0.1 nohost.invalid              exit 2/2  same
```

The same count mode run with each tool:

![fping -c 3](docs/images/compare-fping.png)
![fping-rs -c 3](docs/images/compare-fping-rs.png)

Differences on purpose:

* Invalid arguments exit with 3 and a short error. fping prints its usage and exits with 1.
* The `-s` block says "ICMP Echo requests sent" and "replies received", has no "other ICMP received" line, and shows `-` instead of 0 when there were no replies.
* `-g` and ranges are limited to 1048576 addresses. fping will expand a /8.
* fping-rs prints a note on stderr when it falls back to raw sockets.
* `--json`, `--arp` and `--raw` are new. fping options like `-l`, `-C`, `-D`, `-n`, `-S`, `-H` and `-x` aren't there yet.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Docs are in `docs/` and published with GitHub Pages, along with the coverage badge, when a version tag is pushed.

## TODO

* Loop mode (`-l`) and verbose count mode (`-C`)
* Report ICMP errors like host unreachable (IP_RECVERR)
* Reverse DNS (`-n`, `-d`) and source address (`-S`)
* Resolve names in parallel
* Test ARP mode on real hardware

## License

MIT, see [LICENSE](LICENSE).
