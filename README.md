# Bocker

Bocker is a rootless Linux container manager. On macOS and Windows, the CLI connects to a Linux guest. The Rust CLI and the npm package `@sugatoray-ai/bocker` live in [`src/packages/bocker/`](src/packages/bocker/README.md). The mirrored [test directory](tests/packages/bocker/) contains the Rust integration tests and shell runtime checks.

Run the automated tests from the repository root on Linux.

```sh
cargo test --locked --manifest-path src/packages/bocker/Cargo.toml
```

The runtime checks use a Docker archive of `alpine:3.22` as a fixture and a Linux host that supports rootless containers. See the [package README](src/packages/bocker/README.md#build-and-test) for the native build, runtime checks, and npm packaging commands.

- [Documentation](docs/README.md)
- [Changelog](CHANGELOG.md)
- [Scrolls orientation](docs/.scrolls/STARTER.md)
