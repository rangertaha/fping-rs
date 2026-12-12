# Let users ping without root when unprivileged ICMP sockets are not allowed.
if command -v setcap >/dev/null 2>&1; then
    setcap cap_net_raw+ep /usr/bin/fping-rs || :
fi
