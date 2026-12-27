# Bocker

Bocker is a rootless Linux container manager. On macOS and Windows, containers run in a managed Linux VM called the Bocker VM. The Rust CLI and the npm package `@sugatoray-ai/bocker` live in [`src/packages/bocker/`](src/packages/bocker/README.md). The mirrored [test directory](tests/packages/bocker/) contains the Rust integration tests and shell runtime checks.

## Bocker VM on macOS and Windows

By default, Bocker downloads the VM image from GitHub Releases on first use. Where GitHub is blocked, install the matching `@bocker/vm-<platform>` package alongside the launcher and set `BOCKER_VM_IMAGE_SOURCE_TYPE=npm`. [Choose a VM image and configure startup](src/packages/bocker/README.md#behind-a-firewall)

## Testing

Run the automated tests from the repository root on Linux.

```sh
cargo test --locked --manifest-path src/packages/bocker/Cargo.toml
```

The runtime checks use a Docker archive of `alpine:3.22` as a fixture and a Linux host that supports rootless containers. See the [package README](src/packages/bocker/README.md#build-and-test) for the native build, runtime checks, and npm packaging commands.

- [Documentation](docs/README.md)
- [VM image releases and npm publishing](meta/PUBLISH.md)
- [Repository changelog](CHANGELOG.md) · [Package changelog](src/packages/bocker/CHANGELOG.md)
- [Scrolls orientation](docs/.scrolls/STARTER.md)
