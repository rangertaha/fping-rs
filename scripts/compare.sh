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

# Hide timings. Also drop the note fping-rs prints when it falls back to raw
# sockets, which it always does here since the namespace is root-owned.
norm() {
    sed -E -e '/^fping-rs: unprivileged .* using a raw socket/d' \
        -e 's#[0-9]+\.[0-9]+( ms| avg| sec|/|$)#X\1#g'
}

same=0
known_diff=0
diff_count=0

run_case() {
    args=$1
    # shellcheck disable=SC2086
    "$FPING" $args >"$tmp/a.out" 2>"$tmp/a.err"; a=$?
    # shellcheck disable=SC2086
    "$FPING_RS" $args >"$tmp/b.out" 2>"$tmp/b.err"; b=$?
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

echo "same: $same, known differences: $known_diff, unexpected differences: $diff_count"
[ $diff_count -eq 0 ]
