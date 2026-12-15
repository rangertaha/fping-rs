# Usage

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

![fping-rs -s -e](images/summary.png)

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
