# Formatters and linters for Bocker. CI (.github/workflows/bocker-desktop.yml)
# runs these same targets, so `make lint` locally checks what CI checks.
# Run `make tools` once first. `make help` lists the targets.

PACKAGE := src/packages/bocker
MANIFEST := --manifest-path $(PACKAGE)/Cargo.toml
CARGO_DENY_VERSION := 0.18.9
BIOME_VERSION := 2.6.12
BIOME := npx --yes @biomejs/biome@$(BIOME_VERSION)
HOST_OS := $(shell uname -s)
# Windows targets type-checked from Linux with cargo-zigbuild.
CROSS_TARGETS := x86_64-pc-windows-gnu aarch64-pc-windows-gnullvm

.DEFAULT_GOAL := help
.PHONY: help tools lint fmt fmt-check clippy clippy-cross deny biome

help: ## List the targets
	@awk 'BEGIN {FS = ":.*## "} /^[a-z-]+:.*## / {printf "  %-13s %s\n", $$1, $$2}' $(MAKEFILE_LIST)

tools: ## Install rustfmt, clippy and the pinned cargo-deny (Biome runs through npx)
	rustup component add rustfmt clippy
	cargo deny --version 2>/dev/null | grep -qx 'cargo-deny $(CARGO_DENY_VERSION)' || cargo install --locked cargo-deny@$(CARGO_DENY_VERSION)

lint: fmt-check clippy deny biome ## Run every check: formatting, clippy, cargo-deny and Biome

fmt: ## Format the Rust and JavaScript code in place
	cargo fmt --all $(MANIFEST)
	$(BIOME) format --write

fmt-check: ## Check the Rust and JavaScript formatting
	cargo fmt --all $(MANIFEST) --check
	$(BIOME) format

# The integration tests in tests/packages/bocker/ are Linux-only, so on macOS
# clippy checks the binary and its unit tests, as the macOS CI jobs build them.
clippy: ## Clippy on this machine's code: on Linux all targets of the full and client builds
ifeq ($(HOST_OS),Linux)
	cargo clippy --locked $(MANIFEST) --all-targets -- -D warnings
	cargo clippy --locked $(MANIFEST) --all-targets --no-default-features --target-dir $(PACKAGE)/target/client -- -D warnings
else
	cargo clippy --locked $(MANIFEST) --bin bocker -- -D warnings
	cargo clippy --locked $(MANIFEST) --bin bocker --profile test -- -D warnings
endif

clippy-cross: ## Clippy on the Windows code and unit tests, from Linux (needs cargo-zigbuild and zig)
	for target in $(CROSS_TARGETS); do \
	  cargo-zigbuild clippy --locked $(MANIFEST) --bin bocker --profile test --target $$target -- -D warnings || exit 1; \
	done

deny: ## Check dependency licences, advisories, bans and sources (src/packages/bocker/deny.toml)
	cargo deny $(MANIFEST) check --config $(CURDIR)/$(PACKAGE)/deny.toml

biome: ## Lint the JavaScript with Biome (biome.json), failing on warnings
	$(BIOME) lint --error-on-warnings
