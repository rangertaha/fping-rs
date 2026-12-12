# Install

## Packages

Download the .deb or .rpm from the [Releases](https://github.com/rangertaha/fping-rs/releases) page.

```bash
sudo apt install ./fping-rs_0.1.0-1_amd64.deb
sudo dnf install ./fping-rs-0.1.0-1.x86_64.rpm
```

Both install the binary to `/usr/bin/fping-rs`, a man page, bash, zsh and fish completions, and docs in `/usr/share/doc/fping-rs`. After install they run `setcap cap_net_raw+ep /usr/bin/fping-rs` if `setcap` is available, so ARP mode and raw ICMP sockets work without root.

There's also a static x86_64 musl tarball. Each release has a `SHA256SUMS` file:

```bash
sha256sum -c SHA256SUMS --ignore-missing
```

## Cargo

```bash
cargo install fping-rs --locked
```

## From source

Needs Rust 1.88 or newer.

```bash
git clone https://github.com/rangertaha/fping-rs
cd fping-rs
make build          # target/release/fping-rs
make deb rpm        # packages, needs cargo-deb and cargo-generate-rpm
```

## Permissions

ICMP mode works without root if your group is in `net.ipv4.ping_group_range`:

```bash
sysctl net.ipv4.ping_group_range
sudo sysctl -w net.ipv4.ping_group_range="0 2147483647"
```

Otherwise give the binary CAP_NET_RAW:

```bash
sudo setcap cap_net_raw+ep "$(command -v fping-rs)"
```

ARP mode always needs CAP_NET_RAW or root.
