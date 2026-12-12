CARGO ?= cargo
DEB ?= $(HOME)/.cache/rust-pkg-tools/bin/cargo-deb
RPM ?= $(HOME)/.cache/rust-pkg-tools/bin/cargo-generate-rpm
VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

.PHONY: build test e2e compare coverage lint assets deb rpm docs clean

build:
	$(CARGO) build --release --locked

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
	$(DEB) --no-build --locked

rpm: build assets
	$(RPM)

docs:
	mdbook build docs

clean:
	$(CARGO) clean
