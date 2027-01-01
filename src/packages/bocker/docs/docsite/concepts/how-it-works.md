# How Bocker works

Bocker has no daemon: each `bocker` command is one process that reads the store, does its work with the bundled runtime, and exits.

![Bocker on Linux: you or a script run the npm launcher, which starts the native bocker binary; Docker clients reach the same binary through bocker system service; bocker uses the store in BOCKER_HOME and the bundled youki runtime to run containers, and a monitor watches each detached container](../images/architecture.svg)

The same thing as text:

1. **The npm launcher** (`bin/bocker.cjs` in `@sugatoray-ai/bocker`) finds the native package that npm installed for your system and runs its `bocker` binary.
2. **The native binary** parses the command line, which takes Docker's commands and options. It pulls and builds images, creates containers and starts them. Then it exits.
3. **The store** in `BOCKER_HOME` holds every image, container, volume, network and cache. See [Storage](storage.md).
4. **The runtime** is a bundled, patched [youki](https://github.com/youki-dev/youki) 0.8.0, an OCI runtime written in Rust. It runs each container in its own namespaces, inside your user's rootless user namespace.
5. **A monitor** starts with each detached container (`run -d`, `start`). It runs the container's health checks, and restarts the container under its restart policy.
6. **Docker clients** reach the same store through `bocker system service`, which serves the Docker Engine API on a Unix socket. See [Use Docker tools with Bocker](../guides/use-docker-tools.md).

On macOS and Windows, the binary is a client: it sends each command to the Linux `bocker` in the Bocker VM. See [The Bocker VM](the-bocker-vm.md).

## Why it works this way

- **One rootless binary.** The goal of the project is one standalone program that needs no root and no system service. A daemon would need to run all the time, and usually as root.
- **Docker's command line.** Keeping Docker's commands, options and output means existing habits and scripts keep working. Where Bocker differs, it's on purpose, and [recorded](docker-differences.md).
- **npm for distribution.** npm already picks a package by operating system and CPU, as esbuild and Biome use it, so one install command works everywhere.

## Trade-offs and limits

- **Nothing runs after a reboot.** Without a daemon, nothing starts containers when the host boots, and restart policies apply only while the monitor runs.
- **Some features need the monitor.** Restart policies and health checks don't apply to foreground runs without a terminal.
- **Images are stored flat.** The builder stores one flattened layer per image. `bocker history` still shows each step.
- **Other programs come separately.** BuildKit is an optional package, and the VM image is a download or an optional package.

See also: [Rootless containers](rootless-containers.md) · [Storage](storage.md) · [Differences from Docker](docker-differences.md)
