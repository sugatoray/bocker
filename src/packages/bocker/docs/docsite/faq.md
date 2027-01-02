# FAQ and troubleshooting

Answers to common questions about Bocker, and fixes for the problems people run into most.

## Questions

### Do I need Docker installed?

No. Bocker runs containers by itself. You only need the `docker` CLI if you want Docker's own tools to talk to Bocker: see [Use Docker tools with Bocker](guides/use-docker-tools.md).

### Can I run Bocker as root or with `sudo`?

No. Bocker refuses with `run Bocker as a regular, non-root user`. Rootless operation is its security model: a container's root is your own user.

### Is `bocker` a drop-in replacement for `docker`?

For most everyday commands, yes: the commands, options and tables follow Docker's. Some behavior differs on purpose, such as the isolated default network and ports on loopback. See [Differences from Docker](concepts/docker-differences.md) and the [Docker CLI parity table](../../../../../docs/docker-cli-parity.md).

### Why can't my container reach the internet?

The default network is isolated, with loopback only. Use `--network host`, or put the container on a user-defined network (`bocker network create`), which relays TCP and UDP to the outside. See [Networking](concepts/networking.md).

### Why can't other computers reach my published port?

`-p 8080:80` listens on `127.0.0.1` only. Use `-p 0.0.0.0:8080:80`, or set `BOCKER_PUBLISH_ADDRESS=0.0.0.0` before you create the container.

### Why doesn't `ping` work in my container?

On a user-defined network, Bocker relays only TCP and UDP. On the default network there's no outside access at all. Use `--network host` for `ping`.

### Where are my images and containers?

In Bocker's data folder: `BOCKER_HOME`, or `~/.local/share/bocker`. `bocker info` shows it as `Docker Root Dir`. On macOS and Windows they're inside the Bocker VM. See [Storage](concepts/storage.md).

### Do my containers come back after a reboot?

No. Bocker has no daemon, so nothing starts containers when the host boots. Restart policies apply while the container's monitor runs.

### Can I run images for another CPU architecture?

Only if the host can run them: Bocker bundles no emulation. `--platform` picks a platform that the host supports.

### Does `bocker build` use BuildKit?

No. It's Bocker's own builder. To build with BuildKit, install `@bocker/buildkit` and use `docker build`: see [Build with BuildKit](guides/build-with-buildkit.md).

### Can AI agents read these docs?

Yes. [`llms.txt`](llms.txt) indexes every page, and [`llms-full.txt`](llms-full.txt) has them all in one file. [Use Bocker from an AI agent or a script](guides/use-from-an-agent.md) covers JSON output and exit codes.

## Troubleshooting

- **`need cgroup v2, but /sys/fs/cgroup is not a cgroup v2 mount`**: the host uses cgroup v1. On systemd hosts, boot with `systemd.unified_cgroup_hierarchy=1`.
- **A container with `-m` or `--cpus` fails to start**: your user has no delegated cgroup v2 controllers. `bocker logs NAME` shows the runtime's error.
- **`user <id> needs a subordinate UID range`**: add ranges with `sudo usermod --add-subuids 100000-165535 --add-subgids 100000-165535 $USER`, and install `uidmap`.
- **Containers on a user-defined network can't reach the outside**: the host needs `nft` with `tproxy`. Without it, members stay local.
- **`registry returned HTTP 401 Unauthorized`**: the image doesn't exist, or you need `bocker login` first.
- **`bocker ui` stops with an error about `BOCKER_HOST`**: unset it, or remove it from your shell's startup file.
- **macOS asks for keychain access after an update**: choose **Always Allow**; the keychain sees a changed program.
- **The first command on macOS or Windows is slow**: it starts the VM, and may download its image. Later commands are fast while the VM runs.
- **A command hangs on macOS**: if the VM's agent stopped answering, check for running work, then run `bocker machine stop` and `bocker machine start`.

Every error with its cause and fix is in [Errors and exit codes](reference/errors.md).

## Getting help

Ask questions and report bugs and gaps in [GitHub Discussions](https://github.com/sugatoray/bocker/discussions). Report vulnerabilities privately, as [SECURITY.md](../../SECURITY.md) describes.

## Glossary

- **Store**: Bocker's data folder, with every image, container, volume, network and cache.
- **Monitor**: the process that watches a detached container: its restarts and health checks.
- **Bocker VM**: the Linux VM that Bocker runs containers in on macOS and Windows.
- **Command bridge**: how the macOS and Windows client sends each command to the VM.
- **Network holder**: the helper process that owns the shared user namespace of user-defined networks.
- **Subordinate IDs**: the user and group ID ranges in `/etc/subuid` and `/etc/subgid` that container users other than root map to.

See also: [Errors and exit codes](reference/errors.md) · [Installation](getting-started/installation.md) · [Differences from Docker](concepts/docker-differences.md)
