# Formatters and linters for Bocker. CI (.github/workflows/bocker-desktop.yml)
# runs these same targets, so `make lint` locally checks what CI checks.
# Run `make tools` once first. `make help` lists the targets.

PACKAGE := src/packages/bocker
MANIFEST := --manifest-path $(PACKAGE)/Cargo.toml
CARGO_DENY_VERSION := 0.18.9
# SHA-256 of cargo-deny's release archives, from
# https://github.com/EmbarkStudios/cargo-deny/releases/tag/$(CARGO_DENY_VERSION).
# Change them with CARGO_DENY_VERSION.
CARGO_DENY_SHA256_x86_64-unknown-linux-musl := 491d04e4c05d7c92582e3d40ec94126c52472a546326a6d29473a5a4e73babd2
CARGO_DENY_SHA256_aarch64-unknown-linux-musl := 8bc65cc9f5573e1538f914a227e87f70586a50922b73d0def28ffd6f74514a53
CARGO_DENY_SHA256_x86_64-apple-darwin := 4d49f9e0764b018fbffe90e6159aed29eef828ea17042f9c08049ca96c1fe9ca
CARGO_DENY_SHA256_aarch64-apple-darwin := a06e6cbab3d51f51997c5bb986580e4127b65ac323d2f354535bcca0a5d9b67f
BIOME_VERSION := 2.6.12
BIOME := npx --yes @biomejs/biome@$(BIOME_VERSION)
HOST_OS := $(shell uname -s)
HOST_ARCH := $(subst arm64,aarch64,$(shell uname -m))
DENY_TRIPLE := $(HOST_ARCH)-$(if $(filter Darwin,$(HOST_OS)),apple-darwin,unknown-linux-musl)
DENY_SHA256 := $(CARGO_DENY_SHA256_$(DENY_TRIPLE))
DENY_ARCHIVE := cargo-deny-$(CARGO_DENY_VERSION)-$(DENY_TRIPLE).tar.gz
DENY_URL := https://github.com/EmbarkStudios/cargo-deny/releases/download/$(CARGO_DENY_VERSION)/$(DENY_ARCHIVE)
SHA256SUM := $(if $(filter Darwin,$(HOST_OS)),shasum -a 256,sha256sum)
CARGO_BIN := $(or $(CARGO_HOME),$(HOME)/.cargo)/bin
# Windows targets type-checked from Linux with cargo-zigbuild.
CROSS_TARGETS := x86_64-pc-windows-gnu aarch64-pc-windows-gnullvm

.DEFAULT_GOAL := help
.PHONY: help tools hooks lint fmt fmt-check clippy clippy-cross deny biome test-python test-rust test-dashboard test-ui test-ui-webkit test-explore test-registry

help: ## List the targets
	@awk 'BEGIN {FS = ":.*## "} /^[a-z-]+:.*## / {printf "  %-13s %s\n", $$1, $$2}' $(MAKEFILE_LIST)

# apk needs root to set file capabilities and directory ownership. Resolve
# the commit time before sudo, since the checkout belongs to the caller.
VM_ARCHES ?= x64 arm64
.PHONY: vm-images
vm-images: ## Assemble the Linux VM images from native builds (requires sudo; VM_ARCHES=x64 for one)
	@set -eu; \
	epoch=$${SOURCE_DATE_EPOCH:-$$(git log -1 --format=%ct)}; \
	node_dir=$$(dirname "$$(command -v node)"); \
	mkdir -p $(PACKAGE)/dist/guest; \
	for arch in $(VM_ARCHES); do \
	  sudo env PATH="$$node_dir:/usr/bin:/bin" SOURCE_DATE_EPOCH="$$epoch" \
	    sh $(PACKAGE)/scripts/build-guest.sh "$$arch"; \
	  sudo chown -R "$$(id -u):$$(id -g)" "$(PACKAGE)/dist/guest/linux-$$arch"; \
	done

# cargo-deny comes from its release archive for this host, checked against the
# SHA-256 above. Where there is none (another host, no download, a mismatch),
# it is compiled from crates.io instead, which takes a few minutes.
tools: ## Install rustfmt, clippy and the pinned cargo-deny (Biome runs through npx)
	rustup component add rustfmt clippy
	@if cargo deny --version 2>/dev/null | grep -qx 'cargo-deny $(CARGO_DENY_VERSION)'; then \
	  echo 'cargo-deny $(CARGO_DENY_VERSION) is installed'; \
	elif [ -n '$(DENY_SHA256)' ] && tmp=$$(mktemp -d) && \
	  echo 'Downloading $(DENY_URL)' && curl -fsSL '$(DENY_URL)' -o "$$tmp/$(DENY_ARCHIVE)" && \
	  (cd "$$tmp" && echo '$(DENY_SHA256)  $(DENY_ARCHIVE)' | $(SHA256SUM) -c -) && \
	  tar -xzf "$$tmp/$(DENY_ARCHIVE)" -C "$$tmp" --strip-components 1 && \
	  mkdir -p '$(CARGO_BIN)' && install -m 755 "$$tmp/cargo-deny" '$(CARGO_BIN)/cargo-deny'; then \
	  rm -rf "$$tmp"; \
	else \
	  echo 'No checked cargo-deny $(CARGO_DENY_VERSION) archive for $(DENY_TRIPLE); compiling it'; \
	  cargo install --locked cargo-deny@$(CARGO_DENY_VERSION); \
	fi

hooks: ## Turn on the Git hook that checks the formatting before each commit (.githooks/)
	git config core.hooksPath .githooks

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

clippy-cross: ## Clippy on the Windows code and unit tests, from Linux (needs cargo-zigbuild and zig: uv run --group build make clippy-cross)
	for target in $(CROSS_TARGETS); do \
	  cargo-zigbuild clippy --locked $(MANIFEST) --bin bocker --profile test --target $$target -- -D warnings || exit 1; \
	done

deny: ## Check dependency licences, advisories, bans and sources (src/packages/bocker/deny.toml)
	cargo deny $(MANIFEST) check --config $(CURDIR)/$(PACKAGE)/deny.toml

biome: ## Lint the JavaScript with Biome (biome.json), failing on warnings
	$(BIOME) lint --error-on-warnings

test-python: ## Run the Python tests with pytest, through uv (pyproject.toml, uv.lock)
	uv run --locked pytest

# A regular user runs these, and the suites use a stand-in for the container
# runtime. Every suite runs even after one fails.
test-rust: ## Run the Rust unit tests and every integration suite (Linux, not as root)
	cargo test --locked --no-fail-fast $(MANIFEST)

CHROME ?= $(shell command -v google-chrome || command -v chromium)
test-dashboard: ## Check the registry dashboard in a browser (CHROME=/path/to/chrome)
	cargo build --locked $(MANIFEST)
	uv run --locked --group browser tests/packages/bocker/registry_dashboard.py $(PACKAGE)/target/debug/bocker "$(CHROME)"

test-ui: ## Check the browser interface (bocker ui) in a browser, not as root (CHROME=/path/to/chrome)
	cargo build --locked $(MANIFEST)
	uv run --locked --group browser tests/packages/bocker/desktop_ui.py $(PACKAGE)/target/debug/bocker "$(CHROME)"
	uv run --locked --group browser tests/packages/bocker/theme_mockup.py "$(CHROME)"

# Safari and a macOS app's web view use WebKit. Playwright downloads its build
# of it, and installs the system libraries it needs with sudo.
test-ui-webkit: ## Check the browser interface in WebKit, the engine of Safari, not as root
	cargo build --locked $(MANIFEST)
	uv run --locked --group browser playwright install --with-deps webkit
	uv run --locked --group browser tests/packages/bocker/desktop_ui.py $(PACKAGE)/target/debug/bocker --webkit

test-explore: ## Check the Explore section in a browser (CHROME=/path/to/chrome)
	uv run --locked --group browser tests/packages/bocker/hub_explore.py "$(CHROME)"

test-registry: ## Check the My registry section in a browser, with a real local registry (CHROME=/path/to/chrome)
	cargo build --locked $(MANIFEST)
	uv run --locked --group browser tests/packages/bocker/hub_registry.py $(PACKAGE)/target/debug/bocker "$(CHROME)"
