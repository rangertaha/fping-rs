# Contributing

Bug reports and pull requests are welcome. Please follow the
[Code of Conduct](CODE_OF_CONDUCT.md).

## Build and test

```bash
make build     # release build
make test      # unit, integration and e2e tests
make e2e       # e2e tests only
make compare   # side by side with fping, if it's installed
make lint      # cargo fmt --check and clippy
make coverage  # line coverage, needs cargo-llvm-cov
```

Some tests run inside a throwaway network namespace (`unshare -rn`). They are
skipped if your system doesn't allow unprivileged user namespaces. Run the
namespace and fping tests with:

```bash
cargo test -- --ignored
```

## Rules

* Run `cargo fmt` and `cargo clippy --all-targets -- -D warnings` before you push.
* Keep pull requests small and about one thing.
* Add tests for new behavior.
* Tests only send packets to loopback (127.0.0.1, ::1) or to TEST-NET-1
  (192.0.2.0/24) inside a network namespace. Never to a real network.
* Clean room: don't copy or translate code from fping or arping, and don't read
  their source. Work from man pages, RFCs and Linux docs, and compare behavior
  by running both tools.

## Releases

1. Bump `version` in Cargo.toml and run `cargo build` to update Cargo.lock.
2. Move the `Unreleased` entries in CHANGELOG.md to a new version section.
3. Commit, then tag, push the tag and start the release:

```bash
git tag -a v0.2.0 -m "Release v0.2.0"
git push origin v0.2.0
gh workflow run release.yml --ref v0.2.0
```

The release workflow checks that the tag matches Cargo.toml, runs the tests,
builds the .deb, .rpm and musl tarball, and publishes the GitHub Release with
the CHANGELOG section as notes.
