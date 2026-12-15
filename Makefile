CARGO ?= cargo
DEB ?= $(HOME)/.cache/rust-pkg-tools/bin/cargo-deb
RPM ?= $(HOME)/.cache/rust-pkg-tools/bin/cargo-generate-rpm
VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

# Set TARGET (e.g. x86_64-unknown-linux-musl) to build and package a static
# binary for that target instead of the host one.
TARGET ?=
TARGET_FLAG := $(if $(TARGET),--target $(TARGET))

.PHONY: build test e2e compare coverage lint assets deb rpm docs clean

build:
	$(CARGO) build --release --locked $(TARGET_FLAG)

test:
	$(CARGO) test --locked

e2e:
	$(CARGO) test --locked --test e2e

compare: build
	scripts/compare.sh target/release/fping-rs

coverage:
	$(CARGO) llvm-cov --locked --json --summary-only --output-path target/cov.json
	scripts/coverage-badge.sh target/cov.json

lint:
	$(CARGO) fmt --check
	$(CARGO) clippy --locked --all-targets -- -D warnings

assets:
	$(CARGO) run --locked --example gen_assets -- target/assets

deb: build assets
	$(DEB) --no-build --locked $(TARGET_FLAG)

rpm: build assets
	$(RPM) $(TARGET_FLAG)

docs:
	mdbook build docs

clean:
	$(CARGO) clean
