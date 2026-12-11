# Bocker experiment maintainer guide

## Layout

- [`src/packages/bocker/`](../src/packages/bocker/) contains the Rust CLI, npm wrapper for `@sugatoray-ai/bocker`, and native build scripts.
- [`tests/packages/bocker/`](../tests/packages/bocker/) mirrors the package path. Cargo discovers the Rust integration tests through explicit targets in the package manifest. The Linux runtime checks are shell scripts in the same directory.
- [Experiment Scrolls](../docs/.scrolls/STARTER.md) explain how to update the handoff, gap notes, and backlog. Record user-facing changes in the [experiment changelog](../CHANGELOG.md).

## Docker compatibility and tests

Use the [Docker CLI comparison](../docs/docker-cli-parity.md) to identify behavior to match and the [prioritized checklist](../docs/.scrolls/PLAN.md) to track implementation. For each change, add a failing regression test, implement the behavior, and verify the full suite. When matching a Docker command, check its arguments, stdout and stderr, and exit status.

Keep [`FEATURES.md`](FEATURES.md) current. Update the inventory when a feature is added, changed, or removed, and record the supported options and limitations. Track planned work in the prioritized checklist.

From the experiment directory, run:

```sh
cargo fmt --all --manifest-path src/packages/bocker/Cargo.toml --check
cargo test --locked --manifest-path src/packages/bocker/Cargo.toml
```

The registry tests use a loopback HTTP fixture. Run the shell checks separately on a Linux host or guest that permits rootless namespace mounts, using a Docker archive of `alpine:3.22` as the fixture. The runtime check resolves a Docker Hub alias, imports a root filesystem tar, and runs a command in the imported image by short ID. See the [package build and test instructions](../src/packages/bocker/README.md#build-and-test).

## npm packaging

Build the Linux x86-64 binaries before running `npm pack` from the package directory. Install the tarball into a temporary npm prefix and check `bocker --version` and the changed commands. See the [native build and license notes](../src/packages/bocker/THIRD_PARTY.md).
