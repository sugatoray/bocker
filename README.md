# expt_create_bocker

This experiment develops Bocker, a rootless Linux container manager. The Rust CLI and the npm package `@sugatoray-ai/bocker` live in [`src/packages/bocker/`](../../packages/bocker/README.md). The mirrored [test directory](../../../tests/packages/bocker/) contains the Rust integration tests and shell runtime checks.

From the repository root, run the automated tests:

```sh
cargo test --locked --manifest-path src/packages/bocker/Cargo.toml
```

The runtime checks use a Docker archive of `alpine:3.22` as a fixture and a Linux host that supports rootless containers. See the [package README](../../packages/bocker/README.md#build-and-test) for the native build, runtime checks, and npm packaging commands.

- [Experiment documentation](docs/README.md)
- [Experiment changelog](CHANGELOG.md)
- [Scrolls orientation](docs/.scrolls/STARTER.md)
