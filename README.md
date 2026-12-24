# fping-rs

[![Build](https://github.com/rangertaha/fping-rs/actions/workflows/release.yml/badge.svg)](https://github.com/rangertaha/fping-rs/actions/workflows/release.yml) [![Coverage](https://img.shields.io/endpoint?url=https://rangertaha.github.io/fping-rs/coverage.json)](https://rangertaha.github.io/fping-rs/) [![Release](https://img.shields.io/github/v/release/rangertaha/fping-rs)](https://github.com/rangertaha/fping-rs/releases/latest) [![crates.io](https://img.shields.io/crates/v/fping-rs.svg)](https://crates.io/crates/fping-rs) [![Docs](https://img.shields.io/badge/docs-site-blue.svg)](https://rangertaha.github.io/fping-rs/) [![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE) [![Rust 1.88+](https://img.shields.io/badge/rust-1.88%2B-orange.svg)](https://www.rust-lang.org) [![Dependencies](https://deps.rs/repo/github/rangertaha/fping-rs/status.svg)](https://deps.rs/repo/github/rangertaha/fping-rs) [![Downloads](https://img.shields.io/github/downloads/rangertaha/fping-rs/total)](https://github.com/rangertaha/fping-rs/releases) [![Stars](https://img.shields.io/github/stars/rangertaha/fping-rs)](https://github.com/rangertaha/fping-rs/stargazers)

A Rust rewrite of fping and arping. Pings many hosts in parallel with ICMP echo or ARP.

* IPv4 and IPv6 ICMP echo, many targets at once
* Uses unprivileged ICMP sockets when the system allows it, raw sockets otherwise
* ARP mode for hosts on a local subnet
* Targets from arguments, CIDR blocks, start-end ranges, a file or stdin
* Takes every fping 5.1 option, with fping style output and exit codes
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

From the [Releases](https://github.com/rangertaha/fping-rs/releases) page, install the .deb or .rpm for x86_64 or aarch64. Both hold a static binary, so they install on any distribution release, and both run `setcap cap_net_raw+ep /usr/bin/fping-rs` after install if `setcap` is available.

```bash
sudo apt install ./fping-rs_0.1.1-1_amd64.deb      # or _arm64.deb
sudo dnf install ./fping-rs-0.1.1-1.x86_64.rpm     # or .aarch64.rpm
```

There's also a static musl tarball for each architecture with the man page and completions.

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

Ranges can be written as `127.0.0.1-127.0.0.9`, `127.0.0.1-9`, or with `-g 127.0.0.1 127.0.0.9`. Use `-f FILE` (or `-f -`) to read targets one per line. With no targets and stdin not a terminal, targets are read from stdin. Like fping, a list with no targets in it ends the run with exit code 1 and no output. Names, and the reverse names for `-n` and `-d`, are looked up 16 at a time, so a long list of names starts faster; the output keeps the order the targets were given in.

Unreachable hosts are listed at the end, after the alive ones, like fping does. This one was run in a network namespace where 192.0.2.0/24 goes nowhere:

```
$ fping-rs -t 100 -r 1 127.0.0.1 192.0.2.1
127.0.0.1 is alive
192.0.2.1 is unreachable
$ echo $?
1
```

When a router, or the local host, answers a ping with an ICMP error like host unreachable, the error is printed to stderr the way fping prints it, and the ping still waits out its timeout. IPv6 errors are printed the same way. `-q` hides these lines and `-s` counts them as "other ICMP received". This one was run in a network namespace where nothing answers ARP for 198.51.100.7:

```
$ fping-rs -c 2 -t 1500 198.51.100.7
ICMP Host Unreachable from 198.51.100.1 for ICMP Echo sent to 198.51.100.7
ICMP Host Unreachable from 198.51.100.1 for ICMP Echo sent to 198.51.100.7
198.51.100.7 : [0], timed out (NaN avg, 100% loss)
198.51.100.7 : [1], timed out (NaN avg, 100% loss)

198.51.100.7 : xmt/rcv/%loss = 2/0/100%
```

When more than one reply comes back for a ping, the extra ones are printed to stderr like fping prints them, `127.0.0.1 : duplicate for [0], 64 bytes, 10.1 ms`, and aren't counted as replies. `-s` counts them in "replies received" like fping, and `--json` as `duplicates`. Replies that come back after their ping timed out aren't printed, but are counted the same way, as `late` in `--json`.

`-a` and `-u` print only the alive or unreachable names, one per line. In count mode they hide the per-ping lines instead, and loop mode ignores them, like fping.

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
    "duplicates": 0,
    "elapsed_ms": 101.34,
    "late": 0,
    "other_icmp": 0,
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

Verbose count mode (`-C`) prints the per-ping lines like `-c`, then each target's round trip times on one line, with `-` for a ping that got no reply. With `-q` only that part is printed, which is the format tools like SmokePing read:

```
$ fping-rs -C 3 -q -t 100 127.0.0.1 ::1 192.0.2.1
127.0.0.1 : 0.008 0.025 0.012
::1       : 0.013 0.023 0.007
192.0.2.1 : - - -
```

Loop mode (`-l`) pings until Ctrl-C and then prints the summary. `-D` puts a Unix timestamp in front of each per-ping line:

```
$ fping-rs -D -l -p 500 127.0.0.1
[1797132554.39921] 127.0.0.1 : [0], 64 bytes, 0.007 ms (0.007 avg, 0% loss)
[1797132554.89979] 127.0.0.1 : [1], 64 bytes, 0.009 ms (0.008 avg, 0% loss)
[1797132555.40065] 127.0.0.1 : [2], 64 bytes, 0.023 ms (0.013 avg, 0% loss)
^C
127.0.0.1 : xmt/rcv/%loss = 3/3/0%, min/avg/max = 0.007/0.013/0.023
```

`-Q SECS` is `-q` plus the counts since the last report every SECS seconds (with `-N`, in netdata's format on stdout), and `-o` adds the outage time (lost pings times `-p`) to the summaries. `-x N` says whether at least N targets are alive and sets the exit code to match:

```
$ fping-rs -x 2 -t 100 -r 1 127.0.0.1 192.0.2.1
Not enough hosts reachable (required: 2, reachable: 1)
$ echo $?
1
```

`-n` shows the reverse DNS names of address targets, `-d` of all targets, and with `-A` both:

```
$ fping-rs -A -n 127.0.0.1
localhost (127.0.0.1) is alive
```

`-m` pings every address a name resolves to. `-S`, `-I`, `-H`, `-O`, `-M`, `-R` and `-k` set the source address, interface, TTL, type of service, Don't Fragment bit, random payload and firewall mark.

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

With `-x` the exit code is 0 if enough targets are alive and 1 if not.

## Compatibility with fping

fping-rs takes every option of fping 5.1 with the same meaning, so scripts written for fping work with it. This is how each one maps:

| fping 5.1 | fping-rs | Notes |
|---|---|---|
| `-4`, `--ipv4` / `-6`, `--ipv6` | same | |
| `-a`, `--alive` / `-u`, `--unreach` | same | `--unreach` is an alias of `--unreachable` |
| `-A`, `--addr` | same | |
| `-b`, `--size` | same | at most 65000 |
| `-B`, `--backoff` | same | |
| `-c`, `--count` / `-C`, `--vcount` | same | |
| `-d`, `--rdns` / `-n`, `--name` | same | |
| `-D`, `--timestamp` | same | |
| `-e`, `--elapsed` | same | |
| `-f`, `--file` | same | |
| `-g`, `--generate` | same | at most 1048576 addresses |
| `-h`, `--help` | same | own help text |
| `-H`, `--ttl` | same | |
| `-i`, `--interval` / `-p`, `--period` | same | |
| `-I`, `--iface` | same | `--iface` is an alias of `--interface`; with `--arp`, the interface for ARP |
| `-l`, `--loop` | same | |
| `-m`, `--all` | same | each address once |
| `-M`, `--dontfrag` | same | |
| `-N`, `--netdata` | same | like fping, only with `-Q` |
| `-o`, `--outage` | same | |
| `-O`, `--tos` | same | 0 to 255 only |
| `-q`, `--quiet` / `-Q`, `--squiet` | same | `-q` also hides loop mode's per-ping lines |
| `-r`, `--retry` | same | `--retry` is an alias of `--retries` |
| `-R`, `--random` | same | |
| `-s`, `--stats` | same | worded a little differently |
| `-S`, `--src` | same | |
| `-t`, `--timeout` | same | |
| `-T N` | accepted and ignored | as in fping |
| `-v`, `--version` | same | `-V` works too |
| `-x`, `--reachable` | same | |

Options from fping releases after 5.1: `-k`/`--fwmark` works, and `--check-source` is accepted since fping-rs always ignores replies from other addresses. `-X`/`--fast-reachable`, `--print-ttl`, `--print-tos`, `--icmp-timestamp`, `--seqmap-timeout`, `--timestamp-format` and `-J` stop with an error that names the option. fping-rs has its own `--json` with a different format.

## Compared with fping

`scripts/compare.sh` (or `make compare`) runs fping 5.1 and fping-rs with the same arguments and compares stdout, stderr and exit codes, with timings and timestamps masked. It runs both inside a throwaway network namespace, so only loopback and TEST-NET-1 (routed to a dummy interface) are used. It covers every fping 5.1 option. Last run: 78 cases the same, 15 known differences. The full list is in the [docs](https://rangertaha.github.io/fping-rs/comparison.html).

The same count mode run with each tool:

![fping -c 3](docs/images/compare-fping.png)
![fping-rs -c 3](docs/images/compare-fping-rs.png)

Differences on purpose:

* Invalid arguments exit with 3 and a short error. fping prints its usage and exits with 1. That includes options that can't go together, like `-l` with `-c`, `-a` with `-u` and `-d` with `-n`.
* The `-s` block says "ICMP Echo requests sent" and "replies received", and shows `-` instead of 0 when there were no replies.
* ICMPv6 errors are printed like ICMP ones, for example "ICMPv6 Destination Unreachable (Address Unreachable) from 2001:db8::1 for ICMPv6 Echo Request sent to 2001:db8::7". fping 5.1 prints nothing for them.
* `-g` and ranges are limited to 1048576 addresses. fping will expand a /8.
* `-f` can be given together with targets on the command line, and both are pinged. fping prints its usage.
* `-g` also takes IPv6 ranges and CIDR blocks. fping only takes IPv4 with `-g`.
* A range or CIDR block given as a target is expanded without `-g`. fping tries to resolve it as a name.
* fping-rs prints a note on stderr when it falls back to raw sockets.
* In loop mode fping 5.1 still prints the per-ping lines with `-q` or `-x`. fping-rs hides them, as fping's man page describes.
* Duplicate replies are printed in every mode. fping 5.1 doesn't print them in count mode when it prints the per-ping lines.
* In loop mode fping 5.1 counts a duplicate reply as another reply, so it can show more replies than pings sent. fping-rs prints the duplicate line and leaves it out of the per-target counts, as in the other modes.
* `-m` pings each address once. fping 5.1 can list an address twice when the resolver returns it more than once.
* Errors setting up the sockets (`-S`, `-I`, `-k`) have their own wording and exit with 4. fping exits with 1 for a bad `-I`.
* `-O` takes 0 to 255, `-b` at most 65000, and `-t` and `-p` at least 1. fping takes larger or zero values.
* `-v` prints "fping-rs: Version 0.1.1".
* The fping options added after 5.1 listed above, apart from `-k` and `--check-source`, aren't supported.
* `--json`, `--arp` and `--raw` are new.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md). Docs are in `docs/` and published with GitHub Pages, along with the coverage badge, when a version tag is pushed.

## TODO

* Test ARP mode on real hardware

## License

MIT, see [LICENSE](LICENSE).
