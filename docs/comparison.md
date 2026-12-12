# Compared with fping

[`scripts/compare.sh`](https://github.com/rangertaha/fping-rs/blob/main/scripts/compare.sh) (or `make compare`) runs fping 5.1 and fping-rs with the same arguments and compares stdout, stderr and exit codes, with timings masked. It runs both inside a throwaway network namespace, so only loopback and TEST-NET-1 (routed to a dummy interface) are used. Last run: 20 cases the same, 2 known differences.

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

![fping -c 3](images/compare-fping.png)
![fping-rs -c 3](images/compare-fping-rs.png)

Differences on purpose:

* Invalid arguments exit with 3 and a short error. fping prints its usage and exits with 1.
* The `-s` block says "ICMP Echo requests sent" and "replies received", has no "other ICMP received" line, and shows `-` instead of 0 when there were no replies.
* `-g` and ranges are limited to 1048576 addresses. fping will expand a /8.
* fping-rs prints a note on stderr when it falls back to raw sockets.
* `--json`, `--arp` and `--raw` are new. fping options like `-l`, `-C`, `-D`, `-n`, `-S`, `-H` and `-x` aren't there yet.
