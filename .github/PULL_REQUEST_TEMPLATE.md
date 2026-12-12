## What changed and why

Fixes #

## How it was tested

## Checklist

- [ ] `cargo fmt --check`
- [ ] `cargo clippy --all-targets -- -D warnings`
- [ ] `make test` and `make e2e`
- [ ] Tests only send packets to loopback or TEST-NET (192.0.2.0/24 inside a network namespace)
- [ ] CHANGELOG.md updated if users will notice the change
