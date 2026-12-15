#!/bin/sh
# Runs fping and fping-rs with the same arguments and compares output and
# exit codes. Everything runs inside a throwaway network namespace
# (unshare -rn) with only loopback and a dummy route for TEST-NET-1
# (192.0.2.0/24), so no packet leaves this host.
#
# Usage: scripts/compare.sh [path/to/fping-rs]
# Exit status is 1 if a case differs that isn't listed as a known difference.

set -u

FPING_RS=${1:-target/release/fping-rs}
FPING=${FPING:-fping}

if [ "${FPING_COMPARE_NS:-}" != 1 ]; then
    command -v "$FPING" >/dev/null || { echo "fping not found" >&2; exit 2; }
    [ -x "$FPING_RS" ] || { echo "$FPING_RS not found, run cargo build --release" >&2; exit 2; }
    FPING_RS=$(realpath "$FPING_RS")
    export FPING_COMPARE_NS=1
    exec unshare -rn sh "$0" "$FPING_RS"
fi

ip link set lo up
ip link add d0 type dummy
ip link set d0 up
ip route add 192.0.2.0/24 dev d0

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT
printf '127.0.0.1\n# comment\n::1\n' > "$tmp/hosts"

# Known, intended differences (see README). Output is not compared for these.
known="-s -r 0 -t 50 127.0.0.1 192.0.2.1|-c 0 127.0.0.1"
# The -s block is worded differently.
known="$known|-s -C 2 -q -p 100 127.0.0.1|-l -s -p 400 127.0.0.1"
# Usage errors: fping prints its usage and exits 1, fping-rs a short error and 3.
known="$known|-l -c 2 127.0.0.1|-a -u 127.0.0.1|-d -n 127.0.0.1|-x 0 127.0.0.1|-H 256 127.0.0.1"
# fping 5.1 keeps printing per-ping lines in loop mode with -q or -x.
known="$known|-l -q -p 400 127.0.0.1|-x 1 -l -p 400 127.0.0.1"
# fping-rs lists each address once with -m, and has its own errors for
# socket setup failures (exit 4, where fping exits 1 for -I).
known="$known|-4 -m localhost|-S 192.0.2.77 127.0.0.1|-I nosuch0 127.0.0.1"
# The version line names the program.
known="$known|-v"

# Hide timings and timestamps. Also drop the note fping-rs prints when it
# falls back to raw sockets, which it always does here since the namespace
# is root-owned.
norm() {
    sed -E -e '/^fping-rs: unprivileged .* using a raw socket/d' \
        -e 's#^\[[0-9]+\.[0-9]+\] #[T] #' \
        -e 's#^\[[0-9]{2}:[0-9]{2}:[0-9]{2}\]$#[T]#' \
        -e 's#^(SET (min|avg|max) = )[0-9]+$#\1X#' \
        -e '/ : [-0-9. ]+$/s# [0-9]+\.[0-9]+# X#g' \
        -e 's#[0-9]+\.[0-9]+( ms| avg| sec|/|$)#X\1#g'
}

same=0
known_diff=0
diff_count=0

# Cases run with $wrap in front, which is empty except for run_interrupted.
wrap=

run_case() {
    args=$1
    # shellcheck disable=SC2086
    $wrap "$FPING" $args >"$tmp/a.out" 2>"$tmp/a.err"; a=$?
    # shellcheck disable=SC2086
    $wrap "$FPING_RS" $args >"$tmp/b.out" 2>"$tmp/b.err"; b=$?
    norm <"$tmp/a.out" >"$tmp/a.n"; norm <"$tmp/b.out" >"$tmp/b.n"
    norm <"$tmp/a.err" >"$tmp/a.en"; norm <"$tmp/b.err" >"$tmp/b.en"

    status=same
    if [ "$a" != "$b" ] || ! cmp -s "$tmp/a.n" "$tmp/b.n" || ! cmp -s "$tmp/a.en" "$tmp/b.en"; then
        status=differs
    fi
    case "|$known|" in
        *"|$args|"*) [ $status = differs ] && status="differs (known)" ;;
    esac

    printf '%-48s exit %s/%s  %s\n' "$args" "$a" "$b" "$status"
    case $status in
        same) same=$((same + 1)) ;;
        *)
            if [ "$status" = differs ]; then
                diff_count=$((diff_count + 1))
            else
                known_diff=$((known_diff + 1))
            fi
            diff -u --label fping "$tmp/a.n" --label fping-rs "$tmp/b.n" | sed 's/^/    /'
            diff -u --label "fping stderr" "$tmp/a.en" --label "fping-rs stderr" "$tmp/b.en" | sed 's/^/    /'
            ;;
    esac
}

# Loop mode runs until Ctrl-C: send SIGINT after 1.05 s, between pings when
# -p is 400.
run_interrupted() {
    wrap="timeout --preserve-status -s INT 1.05"
    run_case "$1"
    wrap=
}

echo "fping: $("$FPING" -v 2>&1 | head -1)"
echo "fping-rs: $("$FPING_RS" --version)"
printf '%-48s %s\n' "arguments" "exit fping/fping-rs"
run_case "127.0.0.1 ::1 localhost"
run_case "-e 127.0.0.1"
run_case "-A localhost"
run_case "-g 127.0.0.0/30"
run_case "-g 127.0.0.1 127.0.0.4"
# Not in a subshell, so the counters are kept.
cd "$tmp" && run_case "-f hosts"
cd "$OLDPWD" || exit 2
run_case "-a -t 50 -r 0 127.0.0.1 192.0.2.1"
run_case "-u -t 50 -r 0 127.0.0.1 192.0.2.1"
run_case "-t 50 -r 1 127.0.0.1 192.0.2.1"
run_case "-r 3 127.0.0.1 10.255.0.1"
run_case "-r 0 -u 127.0.0.1 10.255.0.1"
run_case "-c 1 -t 50 127.0.0.1 10.255.0.1"
run_case "-c 3 -p 100 127.0.0.1 ::1"
run_case "-c 2 -p 100 -t 100 127.0.0.1 192.0.2.1"
run_case "-q -c 2 -p 100 -t 100 127.0.0.1 192.0.2.1"
run_case "-q -t 50 -r 0 127.0.0.1 192.0.2.1 nohost.invalid"
run_case "-a -c 2 -p 100 -t 100 127.0.0.1 192.0.2.1"
run_case "-4 ::1"
run_case "-6 127.0.0.1"
run_case "-s -r 0 -t 50 127.0.0.1 192.0.2.1"
run_case "-c 0 127.0.0.1"
run_case "-t 50 -r 0 127.0.0.1 nohost.invalid"
# Long option spellings and options fping-rs gained for compatibility.
run_case "-v"
run_case "--retry 0 -t 50 127.0.0.1 192.0.2.1"
run_case "--unreach -t 50 -r 0 127.0.0.1 192.0.2.1"
run_case "-T 5 127.0.0.1"
run_case "-e -c 2 -p 100 127.0.0.1"
run_case "-C 3 -p 100 127.0.0.1 ::1"
run_case "-C 2 -p 100 -t 50 -q 127.0.0.1 192.0.2.1"
run_case "-C 2 -p 100 -t 50 -a 127.0.0.1 192.0.2.1"
run_case "-C 2 -c 2 -p 100 127.0.0.1"
run_case "-s -C 2 -q -p 100 127.0.0.1"
run_case "-o -c 3 -p 100 -t 50 127.0.0.1 192.0.2.1"
run_case "-o -C 2 -p 100 -t 50 127.0.0.1 192.0.2.1"
run_case "-o -t 50 -r 0 192.0.2.1"
run_case "-D -c 2 -p 100 127.0.0.1"
run_case "-D -C 2 -p 100 -t 50 127.0.0.1 192.0.2.1"
run_case "-D -t 50 -r 0 127.0.0.1 192.0.2.1"
run_case "-x 1 -t 50 -r 0 127.0.0.1 192.0.2.1"
run_case "-x 2 -t 50 -r 0 127.0.0.1 192.0.2.1"
run_case "-x 1 -u -t 50 -r 0 127.0.0.1 192.0.2.1"
run_case "-x 1 -c 2 -p 100 -t 50 127.0.0.1 192.0.2.1"
run_case "-x 1 -C 1 127.0.0.1"
run_case "-x 1 127.0.0.1 nohost.invalid"
run_case "-x 3 127.0.0.1 nohost.invalid"
run_case "-x 1 -r 0 127.0.0.1 10.255.0.1"
run_case "-n 127.0.0.1"
run_case "-d 127.0.0.1"
run_case "-A -n 127.0.0.1"
run_case "-A -n localhost"
run_case "-A -d localhost"
run_case "-n localhost"
run_case "-d -c 1 127.0.0.1"
run_case "-A -n -t 50 -r 0 192.0.2.1"
run_case "-d -t 50 -r 0 192.0.2.1"
run_case "-m -A localhost"
run_case "-m -A -c 1 localhost"
run_case "-m localhost"
run_case "-4 -m localhost"
run_case "-S 127.0.0.1 127.0.0.1"
run_case "-S ::1 127.0.0.1 ::1"
run_case "-c 1 -S 127.0.0.1 ::1"
run_case "-S 192.0.2.77 127.0.0.1"
run_case "-I lo 127.0.0.1"
run_case "--iface lo -c 1 ::1"
run_case "-I nosuch0 127.0.0.1"
run_case "-H 5 -c 1 127.0.0.1"
run_case "-O 0x10 -c 1 127.0.0.1"
run_case "-O 16 127.0.0.1"
run_case "-M -b 2000 -c 1 127.0.0.1"
run_case "-R -b 4 -c 1 127.0.0.1"
run_case "-Q 1 -t 50 127.0.0.1 192.0.2.1"
run_case "-Q 1 nohost.invalid 127.0.0.1"
run_case "-Q 1 -c 6 -p 300 127.0.0.1"
run_case "-Q 1 -o -c 5 -p 300 -t 100 127.0.0.1 192.0.2.1"
run_case "-N -Q 1 -c 6 -p 300 127.0.0.1"
run_case "-N -Q 1 -c 5 -p 300 -t 100 192.0.2.1 ::1"
run_case "-N -c 2 -p 100 127.0.0.1"
run_case "-l -c 2 127.0.0.1"
run_case "-a -u 127.0.0.1"
run_case "-d -n 127.0.0.1"
run_case "-x 0 127.0.0.1"
run_case "-H 256 127.0.0.1"
run_interrupted "-l -p 400 127.0.0.1"
run_interrupted "-l -p 400 -t 100 127.0.0.1 192.0.2.1"
run_interrupted "-l -o -p 400 -t 100 192.0.2.1"
run_interrupted "-l -D -p 400 127.0.0.1"
run_interrupted "-l -a -p 400 127.0.0.1"
run_interrupted "-l -u -p 400 -t 100 127.0.0.1 192.0.2.1"
run_interrupted "-l -s -p 400 127.0.0.1"
run_interrupted "-l -q -p 400 127.0.0.1"
run_interrupted "-x 1 -l -p 400 127.0.0.1"
run_interrupted "-C 10 -q -p 400 127.0.0.1"

echo "same: $same, known differences: $known_diff, unexpected differences: $diff_count"
[ $diff_count -eq 0 ]
