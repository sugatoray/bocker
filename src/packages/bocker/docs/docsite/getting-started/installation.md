# Installation

Install Bocker with npm: the `@sugatoray-ai/bocker` launcher picks the native binary for your system.

```bash
npm install --global @sugatoray-ai/bocker
bocker --version
```

```text
bocker 0.36.0
```

## Requirements

Bocker needs **Node.js 22 or newer** with npm. Keep npm's optional dependencies turned on: the native binary comes as an optional dependency, and npm installs only the one that matches your system.

| System | What you need |
| --- | --- |
| Linux (x64 or ARM64) | A regular user account, cgroup v2, unprivileged user namespaces and permission to mount rootless filesystems. |
| macOS (Apple silicon or Intel) | Hardware virtualization support. Bocker includes vfkit. |
| Windows (x64 or ARM64) | WSL2. If you don't have it, run `wsl --install` as an administrator, then restart Windows. |

On Linux, some features need extra tools:

| To | You need |
| --- | --- |
| Run a container as a user other than root | `newuidmap` and `newgidmap` (the `uidmap` package), and ranges for your user in `/etc/subuid` and `/etc/subgid` |
| Give containers on a user-defined network outbound access | `nft` (nftables) |
| Save registry passwords in the desktop's keyring | `secret-tool` (package `libsecret-tools` or `libsecret`) |
| Use BuildKit for `docker build` | The optional [`@bocker/buildkit`](../guides/build-with-buildkit.md) package |

## Packages

The launcher installs one native package for your system. You never install these by hand, except the optional ones.

| System | Native package (installed for you) | Optional |
| --- | --- | --- |
| Linux x64 | `@bocker/linux-x64` | `@bocker/buildkit-linux-x64` (through `@bocker/buildkit`) |
| Linux ARM64 | `@bocker/linux-arm64` | `@bocker/buildkit-linux-arm64` (through `@bocker/buildkit`) |
| macOS Apple silicon | `@bocker/darwin-arm64` | `@bocker/vm-darwin-arm64` (the VM image) |
| macOS Intel | `@bocker/darwin-x64` | `@bocker/vm-darwin-x64` |
| Windows x64 | `@bocker/win32-x64` | `@bocker/vm-win32-x64` |
| Windows ARM64 | `@bocker/win32-arm64` | `@bocker/vm-win32-arm64` |

## macOS and Windows: the first command

On macOS and Windows, the first command that needs containers starts the Bocker VM. It prints "Starting the Bocker VM..." on standard error. If the VM image isn't installed through npm, Bocker downloads it from GitHub Releases and checks every file against a SHA-256 that is built into the client.

```bash
bocker ps
```

If GitHub is blocked on your network, [install the VM image through npm](../guides/install-behind-a-firewall.md) first.

## Check that it works

```bash
bocker version
```

```text
Client: Bocker 0.36.0
 Version:           0.36.0
 OS/Arch:           linux/amd64

Server: Bocker 0.36.0
 Engine:
  Version:          0.36.0
  API version:      1.47 (minimum version 1.24)
  OS/Arch:          linux/amd64
  Experimental:     false
```

`bocker info` shows more: the cgroup version, the runtime (`youki`) and where the store is (`Docker Root Dir`).

## Install from local archives

For an offline install, pass the launcher and the matching native package together. This example is for Linux x64:

```bash
npm install --global ./bocker-linux-x64-0.36.0.tgz ./sugatoray-ai-bocker-0.36.0.tgz
```

## Uninstall

```bash
npm uninstall --global @sugatoray-ai/bocker
```

This removes the command. Your images, containers and volumes stay in Bocker's data folder until you delete it: see [Files and folders](../reference/files.md).

## Troubleshooting

- **`bocker: run Bocker as a regular, non-root user`**: you ran it as root or with `sudo`. Run it as your own user.
- **`need cgroup v2, but /sys/fs/cgroup is not a cgroup v2 mount on this host`**: your Linux host uses cgroup v1. On systemd hosts, boot with `systemd.unified_cgroup_hierarchy=1`.
- **`bocker: command not found`** after install: npm's global `bin` folder isn't on your `PATH`. `npm prefix --global` shows where it is.

More in [FAQ and troubleshooting](../faq.md).

Next: [Quickstart](quickstart.md) · See also: [Why Bocker](why-bocker.md) · [The Bocker VM](../concepts/the-bocker-vm.md)
