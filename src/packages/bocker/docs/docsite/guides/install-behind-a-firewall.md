# How to install behind a firewall

Get the Bocker VM image through npm or an internal mirror, when GitHub Releases is blocked on your network. This is for macOS and Windows only: Linux needs no VM.

## Steps

Install the launcher and the VM image package that matches your system, in one command:

| Host | Client (installed for you) | VM image package |
| --- | --- | --- |
| macOS on Apple silicon | `@bocker/darwin-arm64` | `@bocker/vm-darwin-arm64` |
| macOS on Intel | `@bocker/darwin-x64` | `@bocker/vm-darwin-x64` |
| Windows on Arm64 | `@bocker/win32-arm64` | `@bocker/vm-win32-arm64` |
| Windows on x64 | `@bocker/win32-x64` | `@bocker/vm-win32-x64` |

On Apple silicon:

```bash
npm install --global @sugatoray-ai/bocker @bocker/vm-darwin-arm64
bocker ps
```

On Windows x64, in PowerShell:

```powershell
npm install --global @sugatoray-ai/bocker @bocker/vm-win32-x64
bocker ps
```

The VM image package must have the same version as the launcher. npm never installs it by itself, so the default install stays small.

## Variations

### From local archives

```bash
npm install --global ./sugatoray-ai-bocker-0.36.0.tgz ./bocker-darwin-arm64-0.36.0.tgz ./bocker-vm-darwin-arm64-0.36.0.tgz
```

### From an internal mirror

Set `BOCKER_VM_IMAGE_URL` to your mirror of the release. Bocker still checks the image's manifest against the SHA-256 built into the client, and every file against the manifest.

### Choose the source yourself

`BOCKER_VM_IMAGE_SOURCE_TYPE` picks where the image comes from:

| Value | Source |
| --- | --- |
| Unset | The installed package if there is one, else GitHub Releases or your mirror |
| `npm` | The installed package only. If it's missing, Bocker shows the install command. |
| `default` or `download` | GitHub Releases or your mirror, even with the package installed |

### Refresh the VM's files

```bash
bocker machine fetch --force
```

This gets every boot file again from the chosen source. The VM's data disk is separate and stays.

## Troubleshooting

- **A version or platform mismatch error**: the VM image package doesn't match the launcher. Install the same version of both.

See also: [The Bocker VM](../concepts/the-bocker-vm.md) · [Installation](../getting-started/installation.md) · [`bocker machine`](../reference/cli.md#bocker-machine)
