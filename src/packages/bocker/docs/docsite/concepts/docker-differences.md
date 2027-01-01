# Differences from Docker

Bocker follows Docker's commands and output, and differs on purpose where being rootless and daemonless calls for it; this page sums up the differences you're most likely to notice.

Every difference, with its reason and how to get Docker's behavior where there is a way, is in the [Docker deviation register](../../../../../../meta/DOCKER_DEVIATION.md). Features that Bocker doesn't have at all are in the [Docker CLI parity table](../../../../../../docs/docker-cli-parity.md). Both compare with Docker CLI 29.9.2 and Compose 2.40.3.

## The ones you'll notice first

| Area | Docker | Bocker | To get Docker's behavior |
| --- | --- | --- | --- |
| Engine | A daemon, `dockerd` | No daemon; a monitor per detached container | None |
| Running as root | The usual setup | Refused | None |
| Default network | `bridge`, with outbound access | `none`: loopback only | `--network host`, or a user-defined network |
| `-p 8080:80` | Listens on all interfaces | Listens on `127.0.0.1` | `-p 0.0.0.0:8080:80`, or `BOCKER_PUBLISH_ADDRESS=0.0.0.0` |
| Capabilities | 14 | 7 | `--cap-add` |
| Container root | Host root (rootful) | Your user | None |
| Restart after reboot | `dockerd` restarts containers | Nothing restarts them | None |
| `unless-stopped` | Differs from `always` after a daemon restart | The same as `always` | None |
| `ping` from a user network | Works | Doesn't: only TCP and UDP are relayed | `--network host` |

## Builds and images

- `bocker build` is its own builder, not BuildKit, and stores one flattened layer per image. For BuildKit, install [`@bocker/buildkit`](../guides/build-with-buildkit.md) and build with `docker build`.
- `RUN` steps have no network unless you pass `--network host`.
- `bocker push` publishes single-platform images; `bocker manifest` combines them.
- `login` saves passwords in your system's credential store, and reads Docker's configuration as a fallback, but never changes it.

## What Bocker adds

Docker doesn't have these, so they can't conflict with Docker scripts:

- `bocker workspace`, to run with the current folder mounted.
- `bocker machine`, to manage the VM on macOS and Windows.
- `bocker ui`, the browser interface.
- `bocker registry serve`, `registry https` and `registry gc`, a local registry with a dashboard.
- Variables such as `BOCKER_HOME`, `BOCKER_PUBLISH_ADDRESS`, `BOCKER_REGISTRY_PORT` and `BOCKER_UI_PORT`. See [Environment variables](../reference/environment.md).

See also: [Why Bocker](../getting-started/why-bocker.md) · [Rootless containers](rootless-containers.md) · [Networking](networking.md)
