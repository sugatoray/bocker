![Bocker: run Linux containers without installing Docker or Podman](src/packages/bocker/docs/banner/banner_2x.png)

[![Bocker VM Image Release][#svg-workflow-bocker-vm-release]][#path-workflow-bocker-vm-release]
[![Bocker NPM Publish][#svg-workflow-bocker-npm-publish]][#path-workflow-bocker-npm-publish]

# Bocker

**Run Linux containers without installing Docker or Podman.** Bocker is a Rust CLI distributed through [npm](https://www.npmjs.com/package/@sugatoray-ai/bocker). It runs rootless on Linux and manages a Linux VM on macOS and Windows.

Use familiar commands like `bocker run`, `bocker build` and `bocker ps` to run images from a registry, build from a Dockerfile and see which containers are running.

## Install

Use **Node.js 22 or newer** with npm. Install the launcher once and keep optional dependencies enabled so npm selects the native binary for your system.

```sh
npm install --global @sugatoray-ai/bocker
bocker --version
```

| System | What you need |
| --- | --- |
| Linux (x64 or ARM64) | A regular user account, cgroup v2, unprivileged user namespaces and permission to mount rootless filesystems. |
| macOS (Apple silicon or Intel) | Hardware virtualization support. Bocker includes vfkit. |
| Windows (x64 or ARM64) | WSL2. Run `wsl --install` as administrator if needed, then restart Windows. |

On macOS and Windows, the first container command starts the VM automatically. Bocker uses the matching installed VM image package when present and downloads from GitHub Releases otherwise. **If GitHub is blocked**, [install the matching VM image through npm](src/packages/bocker/README.md#behind-a-firewall) before running your first container.

## Run your first container

```sh
bocker run --rm alpine:3.22 echo hello
```

Bocker pulls Alpine if needed, prints `hello` and removes the container when it exits. The image stays available locally.

```sh
bocker images
bocker ps -a
```

The first command lists local images. The second lists running and stopped containers. The container you just ran is gone because you used `--rm`.

## Build a local image

Save this as `Dockerfile` in an empty directory.

```dockerfile
FROM alpine:3.22
CMD ["echo", "Hello from Bocker"]
```

From that directory, build the image and run it to print `Hello from Bocker`.

```sh
bocker build -t hello:local .
bocker run --rm hello:local
```

For Python, Node.js, Rust, a website and a workspace shell, see the [example Dockerfiles](dockerfiles/README.md).

## Package guides

Start with the launcher guide for CLI examples, configuration and troubleshooting. Each link below opens the corresponding package README.

| Package | npm | When to use it |
| --- | --- | --- |
| [`@sugatoray-ai/bocker`](src/packages/bocker/README.md) | [![NPM Version](https://img.shields.io/npm/v/@sugatoray-ai/bocker)][#npm-sugatoray-ai-bocker] | Install this on every supported platform. |
| [`@bocker/buildkit`](src/platform-packages/bocker-buildkit/README.md) | [![NPM Version](https://img.shields.io/npm/v/@bocker/buildkit)][#npm-bocker-buildkit] | Install on Linux to use rootless BuildKit with `docker build` or `docker compose build`. |

The launcher installs the matching native package. On Linux, the optional BuildKit package selects its own binaries. On macOS and Windows, you can install a VM image separately to avoid downloading it from GitHub.

| Platform | Native package | BuildKit binaries or optional VM image |
| --- | --- | --- |
| Linux x64 | [`@bocker/linux-x64`](src/platform-packages/bocker-linux-x64/README.md)<br>[![NPM Version](https://img.shields.io/npm/v/@bocker/linux-x64)][#npm-bocker-linux-x64] | [`@bocker/buildkit-linux-x64`](src/platform-packages/bocker-buildkit-linux-x64/README.md)<br>[![NPM Version](https://img.shields.io/npm/v/@bocker/buildkit-linux-x64)][#npm-bocker-buildkit-linux-x64] |
| Linux ARM64 | [`@bocker/linux-arm64`](src/platform-packages/bocker-linux-arm64/README.md)<br>[![NPM Version](https://img.shields.io/npm/v/@bocker/linux-arm64)][#npm-bocker-linux-arm64] | [`@bocker/buildkit-linux-arm64`](src/platform-packages/bocker-buildkit-linux-arm64/README.md)<br>[![NPM Version](https://img.shields.io/npm/v/@bocker/buildkit-linux-arm64)][#npm-bocker-buildkit-linux-arm64] |
| macOS Apple silicon | [`@bocker/darwin-arm64`](src/platform-packages/bocker-darwin-arm64/README.md)<br>[![NPM Version](https://img.shields.io/npm/v/@bocker/darwin-arm64)][#npm-bocker-darwin-arm64] | [`@bocker/vm-darwin-arm64`](src/platform-packages/bocker-vm-darwin-arm64/README.md)<br>[![NPM Version](https://img.shields.io/npm/v/@bocker/vm-darwin-arm64)][#npm-bocker-vm-darwin-arm64] |
| macOS Intel | [`@bocker/darwin-x64`](src/platform-packages/bocker-darwin-x64/README.md)<br>[![NPM Version](https://img.shields.io/npm/v/@bocker/darwin-x64)][#npm-bocker-darwin-x64] | [`@bocker/vm-darwin-x64`](src/platform-packages/bocker-vm-darwin-x64/README.md)<br>[![NPM Version](https://img.shields.io/npm/v/@bocker/vm-darwin-x64)][#npm-bocker-vm-darwin-x64] |
| Windows x64 | [`@bocker/win32-x64`](src/platform-packages/bocker-win32-x64/README.md)<br>[![NPM Version](https://img.shields.io/npm/v/@bocker/win32-x64)][#npm-bocker-win32-x64] | [`@bocker/vm-win32-x64`](src/platform-packages/bocker-vm-win32-x64/README.md)<br>[![NPM Version](https://img.shields.io/npm/v/@bocker/vm-win32-x64)][#npm-bocker-vm-win32-x64] |
| Windows ARM64 | [`@bocker/win32-arm64`](src/platform-packages/bocker-win32-arm64/README.md)<br>[![NPM Version](https://img.shields.io/npm/v/@bocker/win32-arm64)][#npm-bocker-win32-arm64] | [`@bocker/vm-win32-arm64`](src/platform-packages/bocker-vm-win32-arm64/README.md)<br>[![NPM Version](https://img.shields.io/npm/v/@bocker/vm-win32-arm64)][#npm-bocker-vm-win32-arm64] |

## Documentation

The [documentation index](docs/README.md) links to the feature dashboard, Docker CLI comparison and VM setup guides. More documentation is in progress.

## Testing

Run the [automated tests](tests/packages/bocker/) from the repository root on Linux.

```sh
cargo test --locked --manifest-path src/packages/bocker/Cargo.toml
```

The runtime checks use a Docker archive of `alpine:3.22` as a fixture and a Linux host that supports rootless containers. See the [package README](src/packages/bocker/README.md#build-and-test) for the native build, runtime checks, and npm packaging commands.

- [VM image releases and npm publishing](meta/PUBLISH.md)
- [Repository changelog](CHANGELOG.md) · [Package changelog](src/packages/bocker/CHANGELOG.md)
- [Scrolls orientation](docs/.scrolls/STARTER.md)

## Contributing and support

- **Bugs, gaps and questions:** use [GitHub Discussions](https://github.com/sugatoray/bocker/discussions). Only collaborators can open issues and pull requests. The [contributing guide](CONTRIBUTING.md) tells you what to include.
- **Vulnerabilities:** report them privately, as [`SECURITY.md`](SECURITY.md) describes. Do not use Discussions for these.
- **New versions:** each release typically has an [announcement](https://github.com/sugatoray/bocker/discussions/categories/announcements) in Discussions.

[#npm-sugatoray-ai-bocker]: https://www.npmjs.com/package/@sugatoray-ai/bocker
[#npm-bocker-buildkit]: https://www.npmjs.com/package/@bocker/buildkit
[#npm-bocker-linux-x64]: https://www.npmjs.com/package/@bocker/linux-x64
[#npm-bocker-buildkit-linux-x64]: https://www.npmjs.com/package/@bocker/buildkit-linux-x64
[#npm-bocker-linux-arm64]: https://www.npmjs.com/package/@bocker/linux-arm64
[#npm-bocker-buildkit-linux-arm64]: https://www.npmjs.com/package/@bocker/buildkit-linux-arm64
[#npm-bocker-darwin-arm64]: https://www.npmjs.com/package/@bocker/darwin-arm64
[#npm-bocker-vm-darwin-arm64]: https://www.npmjs.com/package/@bocker/vm-darwin-arm64
[#npm-bocker-darwin-x64]: https://www.npmjs.com/package/@bocker/darwin-x64
[#npm-bocker-vm-darwin-x64]: https://www.npmjs.com/package/@bocker/vm-darwin-x64
[#npm-bocker-win32-x64]: https://www.npmjs.com/package/@bocker/win32-x64
[#npm-bocker-vm-win32-x64]: https://www.npmjs.com/package/@bocker/vm-win32-x64
[#npm-bocker-win32-arm64]: https://www.npmjs.com/package/@bocker/win32-arm64
[#npm-bocker-vm-win32-arm64]: https://www.npmjs.com/package/@bocker/vm-win32-arm64

<!--- bocker-vm-release.yml --->
[#svg-workflow-bocker-vm-release]: https://github.com/sugatoray/bocker/actions/workflows/bocker-vm-release.yml/badge.svg
[#path-workflow-bocker-vm-release]: https://github.com/sugatoray/bocker/actions/workflows/bocker-vm-release.yml

<!--- bocker-npm-publish.yml --->
[#svg-workflow-bocker-npm-publish]: https://github.com/sugatoray/bocker/actions/workflows/bocker-npm-publish.yml/badge.svg
[#path-workflow-bocker-npm-publish]: https://github.com/sugatoray/bocker/actions/workflows/bocker-npm-publish.yml
