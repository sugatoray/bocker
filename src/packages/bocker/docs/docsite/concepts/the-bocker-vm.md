# The Bocker VM

On macOS and Windows, `bocker` is a client: it runs each command in a small Linux VM that it starts and manages for you.

![Bocker on macOS and Windows: the bocker client starts the Bocker VM through vfkit or WSL2, and sends each command line over the command bridge to the guest agent, which runs the Linux bocker and youki; your home folder or drives are shared into the VM, and published ports are forwarded to localhost](../images/vm-bridge.svg)

The same thing as text:

1. **You run a command**, such as `bocker run -p 8080:80 nginx:alpine`.
2. **The client starts the VM** if it isn't running, and prints "Starting the Bocker VM..." on standard error. On macOS it uses Apple's Virtualization framework through vfkit, which Bocker bundles. On Windows it imports the VM image as a WSL2 distribution named `bocker`.
3. **The command bridge** sends the command line to the guest agent in the VM (`bocker guest-agent`). Standard input and output, the terminal and its size, signals and the exit status pass both ways. Your environment goes along, except machine-specific variables such as `PATH` and `HOME`.
4. **The Linux `bocker` in the VM** runs the command, with the same engine as on Linux.
5. **Your files** are shared at the same paths: your home folder on macOS, and your drives on Windows. So `-v`, `-f`, `--env-file` and build contexts in them work. The client translates paths and refuses a path outside every share.
6. **Published ports** open on your computer too: on macOS through Bocker's port forwarder, on Windows through WSL itself.

Commands that don't need Linux run in the client: `machine`, `ui`, help and version, the local registry's certificate, and the host side of `system service` and `buildkit serve`.

## Manage the VM

| To | Run |
| --- | --- |
| See whether it runs | `bocker machine status` |
| Stop it (this stops running containers) | `bocker machine stop` |
| Start it, with resources on macOS | `bocker machine start --cpus 4 --memory 8192` |
| Get or refresh the VM image | `bocker machine fetch`, `bocker machine fetch --force` |
| Remove it, with its data disk | `bocker machine rm` |

`bocker ui` shows the VM too, with a button to start or stop it and a shell inside it. See the [CLI reference](../reference/cli.md#bocker-machine) for every option.

On Linux, `bocker machine` says that Bocker runs containers directly and has no machine to manage.

## Where the VM image comes from

Bocker uses the installed VM image package (`@bocker/vm-<platform>`) when there is one, and otherwise downloads the image from GitHub Releases. Either way it checks the image's manifest against a SHA-256 built into the client, and every file against the manifest. See [Install behind a firewall](../guides/install-behind-a-firewall.md).

## `BOCKER_HOST`

Bocker finds its VM by itself, so you don't need to set `BOCKER_HOST`. While it's set, every command goes to that address instead, and Bocker doesn't start the VM. It's for reaching another Linux guest, such as `BOCKER_HOST=unix:///path/agent.sock bocker ps`. Keep it out of your shell's startup files.

## Why it works this way

Containers are a Linux kernel feature, so macOS and Windows need a Linux kernel somewhere, as Docker Desktop and Podman also do. Because Bocker has no daemon, the client sends command lines instead of calling an engine API: the VM runs exactly the same program that Linux users run.

## Trade-offs and limits

- **Stopping the VM stops your containers.** Check for running work before `bocker machine stop`.
- **Some paths aren't shared.** Folders outside your home folder (macOS) or drives (Windows) aren't visible in the VM.
- **Registry passwords stay on your computer.** The VM asks the client for a login only while a command needs it; the VM shell of `bocker ui` can't reach the credential store.
- **Native checks are partial.** The VM has been checked end to end on an Apple silicon Mac only in part, and not yet on real Windows hardware.

See also: [How Bocker works](how-it-works.md) · [Installation](../getting-started/installation.md) · [Design of the VM](../../../../../../docs/design/desktop-platforms.md)
