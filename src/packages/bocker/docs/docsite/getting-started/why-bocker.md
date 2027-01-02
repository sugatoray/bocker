# Why Bocker

Bocker is for running Linux containers when you can't, or would rather not, install Docker or Podman: no daemon, no root, one npm install.

## What it gives you

- **No daemon and no root.** Each `bocker` command does its work and exits. A small monitor process watches each detached container. There is no `dockerd` to start, secure or keep running, and Bocker refuses to run as root.
- **Docker's commands.** `bocker run`, `build`, `ps`, `logs`, `exec`, `compose up` and the rest take Docker's options and print Docker's tables. Most scripts only need `docker` replaced with `bocker`.
- **One install on every system.** `npm install --global @sugatoray-ai/bocker` installs the right native binary for Linux (x64, ARM64), macOS (Apple silicon, Intel) and Windows (x64, ARM64).
- **Docker tools still work.** `bocker system service` serves the Docker Engine API (version 1.47), so the `docker` CLI, Docker Compose v2 and tools like Testcontainers can talk to Bocker.
- **Safer defaults.** Containers get no outbound network unless you ask, ports publish on loopback, and each container starts with seven capabilities, no-new-privileges and a seccomp filter.

## How it compares with Docker

| | Bocker | Docker |
| --- | --- | --- |
| Daemon | None: each command runs the bundled OCI runtime, and a monitor watches each detached container | `dockerd` runs containers and owns their state |
| Running as root | Refused | Allowed, and the usual setup |
| Install | `npm install --global @sugatoray-ai/bocker` on every system | Docker Engine packages on Linux, Docker Desktop on macOS and Windows |
| Default network | Isolated, with no outbound access (`none`) | `bridge`, with outbound access |
| `-p 8080:80` listens on | Loopback (`127.0.0.1`) | All interfaces |
| Capabilities | 7 of Docker's 14 defaults | 14 |

These rows come from Bocker's [Docker deviation register](../../../../../../meta/DOCKER_DEVIATION.md), which lists every difference with its reason. [Differences from Docker](../concepts/docker-differences.md) sums them up.

## When it isn't the right tool

- **You need a feature Bocker doesn't have yet.** Swarm, volume drivers other than `local`, network drivers other than `bridge`, IPv6 networks, SCTP ports, `ping` from user-defined networks, and Compose scaling, `watch` and `extends` are outside this release. The [Docker CLI parity table](../../../../../../docs/docker-cli-parity.md) lists what is there.
- **You run containers as a system service at boot.** Bocker has no daemon, so restart policies don't bring containers back after the host reboots.
- **Your Linux host uses cgroup v1.** Bocker needs cgroup v2.
- **You need another CPU architecture.** Bocker bundles no emulation, so an image must match a platform the host can run.

See also: [Installation](installation.md) · [How Bocker works](../concepts/how-it-works.md) · [Differences from Docker](../concepts/docker-differences.md)
