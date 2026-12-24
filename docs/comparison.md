# Compared with fping

## Options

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

## Side by side

[`scripts/compare.sh`](https://github.com/rangertaha/fping-rs/blob/main/scripts/compare.sh) (or `make compare`) runs fping 5.1 and fping-rs with the same arguments and compares stdout, stderr and exit codes, with timings and timestamps masked. It runs both inside a throwaway network namespace, so only loopback and TEST-NET-1 (routed to a dummy interface) are used. Loop mode cases get a SIGINT after 1.05 seconds. Last run: 78 cases the same, 15 known differences.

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
-v                                               exit 0/0  differs (known)
--retry 0 -t 50 127.0.0.1 192.0.2.1              exit 1/1  same
--unreach -t 50 -r 0 127.0.0.1 192.0.2.1         exit 1/1  same
-T 5 127.0.0.1                                   exit 0/0  same
-e -c 2 -p 100 127.0.0.1                         exit 0/0  same
-C 3 -p 100 127.0.0.1 ::1                        exit 0/0  same
-C 2 -p 100 -t 50 -q 127.0.0.1 192.0.2.1         exit 1/1  same
-C 2 -p 100 -t 50 -a 127.0.0.1 192.0.2.1         exit 1/1  same
-C 2 -c 2 -p 100 127.0.0.1                       exit 0/0  same
-s -C 2 -q -p 100 127.0.0.1                      exit 0/0  differs (known)
-o -c 3 -p 100 -t 50 127.0.0.1 192.0.2.1         exit 1/1  same
-o -C 2 -p 100 -t 50 127.0.0.1 192.0.2.1         exit 1/1  same
-o -t 50 -r 0 192.0.2.1                          exit 1/1  same
-D -c 2 -p 100 127.0.0.1                         exit 0/0  same
-D -C 2 -p 100 -t 50 127.0.0.1 192.0.2.1         exit 1/1  same
-D -t 50 -r 0 127.0.0.1 192.0.2.1                exit 1/1  same
-x 1 -t 50 -r 0 127.0.0.1 192.0.2.1              exit 0/0  same
-x 2 -t 50 -r 0 127.0.0.1 192.0.2.1              exit 1/1  same
-x 1 -u -t 50 -r 0 127.0.0.1 192.0.2.1           exit 0/0  same
-x 1 -c 2 -p 100 -t 50 127.0.0.1 192.0.2.1       exit 0/0  same
-x 1 -C 1 127.0.0.1                              exit 0/0  same
-x 1 127.0.0.1 nohost.invalid                    exit 0/0  same
-x 3 127.0.0.1 nohost.invalid                    exit 1/1  same
-x 1 -r 0 127.0.0.1 10.255.0.1                   exit 0/0  same
-n 127.0.0.1                                     exit 0/0  same
-d 127.0.0.1                                     exit 0/0  same
-A -n 127.0.0.1                                  exit 0/0  same
-A -n localhost                                  exit 0/0  same
-A -d localhost                                  exit 0/0  same
-n localhost                                     exit 0/0  same
-d -c 1 127.0.0.1                                exit 0/0  same
-A -n -t 50 -r 0 192.0.2.1                       exit 1/1  same
-d -t 50 -r 0 192.0.2.1                          exit 1/1  same
-m -A localhost                                  exit 0/0  same
-m -A -c 1 localhost                             exit 0/0  same
-m localhost                                     exit 0/0  same
-4 -m localhost                                  exit 0/0  differs (known)
-S 127.0.0.1 127.0.0.1                           exit 0/0  same
-S ::1 127.0.0.1 ::1                             exit 0/0  same
-c 1 -S 127.0.0.1 ::1                            exit 0/0  same
-S 192.0.2.77 127.0.0.1                          exit 4/4  differs (known)
-I lo 127.0.0.1                                  exit 0/0  same
--iface lo -c 1 ::1                              exit 0/0  same
-I nosuch0 127.0.0.1                             exit 1/4  differs (known)
-H 5 -c 1 127.0.0.1                              exit 0/0  same
-O 0x10 -c 1 127.0.0.1                           exit 0/0  same
-O 16 127.0.0.1                                  exit 0/0  same
-M -b 2000 -c 1 127.0.0.1                        exit 0/0  same
-R -b 4 -c 1 127.0.0.1                           exit 0/0  same
-Q 1 -t 50 127.0.0.1 192.0.2.1                   exit 1/1  same
-Q 1 nohost.invalid 127.0.0.1                    exit 2/2  same
-Q 1 -c 6 -p 300 127.0.0.1                       exit 0/0  same
-Q 1 -o -c 5 -p 300 -t 100 127.0.0.1 192.0.2.1   exit 1/1  same
-N -Q 1 -c 6 -p 300 127.0.0.1                    exit 0/0  same
-N -Q 1 -c 5 -p 300 -t 100 192.0.2.1 ::1         exit 1/1  same
-N -c 2 -p 100 127.0.0.1                         exit 0/0  same
-l -c 2 127.0.0.1                                exit 1/3  differs (known)
-a -u 127.0.0.1                                  exit 1/3  differs (known)
-d -n 127.0.0.1                                  exit 1/3  differs (known)
-x 0 127.0.0.1                                   exit 1/3  differs (known)
-H 256 127.0.0.1                                 exit 1/3  differs (known)
-l -p 400 127.0.0.1                              exit 0/0  same
-l -p 400 -t 100 127.0.0.1 192.0.2.1             exit 1/1  same
-l -o -p 400 -t 100 192.0.2.1                    exit 1/1  same
-l -D -p 400 127.0.0.1                           exit 0/0  same
-l -a -p 400 127.0.0.1                           exit 0/0  same
-l -u -p 400 -t 100 127.0.0.1 192.0.2.1          exit 1/1  same
-l -s -p 400 127.0.0.1                           exit 0/0  differs (known)
-l -q -p 400 127.0.0.1                           exit 0/0  differs (known)
-x 1 -l -p 400 127.0.0.1                         exit 0/0  differs (known)
-C 10 -q -p 400 127.0.0.1                        exit 0/0  same
```

The same count mode run with each tool:

![fping -c 3](images/compare-fping.png)
![fping-rs -c 3](images/compare-fping-rs.png)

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
