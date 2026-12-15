# fping-rs: pings many hosts at once.
# Run `make` (or `make help`) to list targets.

CARGO ?= cargo
DEB ?= $(CARGO) deb
RPM ?= $(CARGO) generate-rpm
VERSION := $(shell sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)

# Set TARGET (e.g. x86_64-unknown-linux-musl) to build and package a static
# binary for that target instead of the host one.
TARGET ?=
TARGET_FLAG := $(if $(TARGET),--target $(TARGET))

.DEFAULT_GOAL := help
.PHONY: help build install test e2e fmt fmt-check lint check coverage compare assets deb rpm docs clean

help: ## Show this help
	@grep -E '^[a-zA-Z0-9_-]+:.*?## .*$$' $(MAKEFILE_LIST) \
		| sort \
		| awk 'BEGIN {FS = ":.*?## "}; {printf "  \033[36m%-12s\033[0m %s\n", $$1, $$2}'

build: ## Build the release binary (TARGET=... for a static one)
	$(CARGO) build --release --locked $(TARGET_FLAG)

install: ## Install the binary into ~/.cargo/bin
	$(CARGO) install --path . --locked

test: ## Run the unit, integration and e2e tests
	$(CARGO) test --locked

e2e: ## Run only the end to end tests against the built binary
	$(CARGO) test --locked --test e2e

fmt: ## Format the code
	$(CARGO) fmt --all

fmt-check: ## Check the formatting without changing anything
	$(CARGO) fmt --all -- --check

lint: ## Run clippy, denying warnings
	$(CARGO) clippy --all-targets --locked -- -D warnings

check: fmt-check lint test ## Run everything CI runs (fmt, clippy, tests)

coverage: ## Line coverage and the badge (needs cargo-llvm-cov)
	$(CARGO) llvm-cov --locked --json --summary-only --output-path target/cov.json
	scripts/coverage-badge.sh target/cov.json

compare: build ## Compare the output with fping, if it's installed
	scripts/compare.sh target/release/fping-rs

assets: ## Generate the man page and shell completions
	$(CARGO) run --locked --example gen_assets -- target/assets

deb: build assets ## Build the .deb package
	$(DEB) --no-build --locked $(TARGET_FLAG)

rpm: build assets ## Build the .rpm package
	$(RPM) $(TARGET_FLAG)

docs: ## Build the docs site into target/book
	mdbook build docs

clean: ## Remove build output
	$(CARGO) clean
