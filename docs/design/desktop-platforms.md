# Bocker on Linux, macOS and Windows from one npm install

Status: accepted. Phase 1 is in progress.

## Goal

`npm install --global @sugatoray-ai/bocker` should give a working `bocker` command on Linux, macOS and Windows, much as Docker Desktop gives a working `docker` command. Users should not have to install or configure a virtual machine by hand.

## Why macOS and Windows need a Linux VM

Containers are a Linux kernel feature: namespaces, cgroups, overlay and bind mounts, and netfilter. macOS has none of these. Windows has its own container model, which Linux images can't use.

Docker Desktop handles this with a hidden Linux virtual machine. The `docker` command on macOS or Windows is a client, and the engine runs inside the VM. Podman (`podman machine`) and Lima work the same way. Bocker will too.

- **Bocker on Linux** is the engine and runs containers directly, as it does today.
- **Bocker on macOS and Windows** is a client. It starts a managed Linux VM when needed, and runs each command through the Linux `bocker` inside that VM.

Native Windows containers are a separate item in PLAN.

## Parts

1. **Per-platform npm packages.** These follow the pattern esbuild, Biome and swc use:
   - `@sugatoray-ai/bocker` holds the launcher (`bin/bocker.cjs`). It installs on every system. Its `optionalDependencies` name one package per platform, each pinned to the exact same version.
   - `@sugatoray-ai/bocker-<platform>-<arch>` holds the native files for one platform. Its `os` and `cpu` fields mean npm installs only the package that matches the machine.
     - The Linux packages contain `bocker` and the bundled `youki`, which must sit side by side because Bocker finds `youki` next to its own executable.
     - The macOS and Windows packages will contain the client.
   - The launcher looks for a binary in this order:
     1. `native/<platform>-<arch>/` inside the main package, for a developer checkout;
     2. the platform package, found with Node's module resolution, which also finds a platform package installed globally next to the main package.
2. **Linux arm64.** Apple Silicon VMs and arm64 Linux hosts need `aarch64-unknown-linux-musl` builds of Bocker and youki. `scripts/build-linux.sh <x64|arm64>` builds either, with pinned Alpine libseccomp packages for each architecture.
3. **The guest image.** This is a small Linux kernel and root filesystem containing Bocker, youki, `nft` and `uidmap`, set up with cgroup v2 and with unprivileged user namespaces allowed. It is published per architecture as a release asset with a SHA-256 checksum, and downloaded and verified on first use. It is too large for the npm tarball.
4. **The command bridge.** Bocker has no daemon, so the client sends each command line into the guest rather than calling an engine API. An agent in the guest runs the Linux `bocker` with those arguments. Input, output, the terminal (TTY with resize), signals and the exit code pass both ways. The client rewrites host paths in bind mounts, `--env-file`, build contexts and `-f` files to the paths where the guest sees them.
5. **VM management (`bocker machine`).** The first command that needs the VM starts it. Users only need `bocker machine` for `status`, `stop`, `rm` and resource settings.
   - **macOS:** Apple's Virtualization.framework, which is built into macOS 13 and later. It needs no extra software, and Docker Desktop, Podman and Lima use it. The client binary must be code-signed with the `com.apple.security.virtualization` entitlement. Ad-hoc signing works on the build machine; releases need a Developer ID signature.
   - **Windows:** WSL2. The guest image is imported as a WSL distribution named `bocker` (`wsl --import`). Turning on WSL is a one-time step that needs admin rights. It is the only setup Bocker can't do for the user.
6. **File sharing.** macOS shares the user's home directory into the guest with virtiofs, at the same path. WSL2 already shows Windows drives under `/mnt/<drive>`.
7. **Port publishing.** On macOS the client listens on each published host port and forwards connections into the guest over vsock. WSL2 forwards `localhost` by itself.
8. **Foreign architectures.** On Apple Silicon, `--platform linux/amd64` images will run through Rosetta inside the guest, a Virtualization.framework feature. This is the last part.

## Phases

| Phase | Work | Verification |
|---|---|---|
| 1 | Per-platform packages, the launcher, Linux arm64 build support, and a clear message on macOS and Windows until the VM exists. | Here: launcher and packaging tests, `npm pack` of every package, and an arm64 build. |
| 2 | Build and publish the guest image with checksums. | Here: build it and boot it with QEMU where possible. |
| 3 | The command bridge and path rewriting, with the guest agent. | Here: client and agent over a Unix socket in place of vsock. |
| 4 | macOS VM management, virtiofs, the port forwarder and signing. | macOS CI builds it. End-to-end checks need a real Mac, because GitHub's macOS runners can't nest virtualization. |
| 5 | Windows through WSL2. | Windows CI builds it. End-to-end checks need a Windows machine with WSL2. |

## Phase 1 details

- The main package drops its `os` and `cpu` restrictions and no longer ships `native/`. Its `optionalDependencies` list `@sugatoray-ai/bocker-linux-x64` and `@sugatoray-ai/bocker-linux-arm64`. The macOS and Windows packages join the list once they have binaries.
- `scripts/stage-platform-package.cjs <platform>` writes `npm/<platform>/` from `native/<platform>/`: the package manifest, the binaries and the youki licence. It refuses to stage when a binary is missing or reports a different version.
- The launcher's messages:
  - **macOS or Windows:** says that Bocker runs Linux containers in a managed Linux VM, that this VM support is still being built, and that a Linux VM (Lima, UTM, WSL2) works until then. Exit status 125.
  - **A supported Linux platform without its package:** names the missing package and tells the user to reinstall without `--omit=optional` (or `--no-optional`).
  - **Any other platform:** names the platform and lists the supported ones.
- **Tarball installs** before the packages are on the registry: install the platform tarball and the main tarball in one command. npm skips the optional dependency it can't fetch, and the launcher then finds the platform package next to the main package.

## Docker differences

Docker Desktop is a signed desktop app with a GUI, and the Docker CLI talks to the engine API over a socket. Bocker installs from npm, has no GUI, and passes command lines to the guest. The `docker context` and `DOCKER_HOST` workflows don't apply until the Engine API item in PLAN. `meta/DOCKER_DEVIATION.md` records these differences.
