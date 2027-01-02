![@bocker/backend-qemu-win32-x64](https://raw.githubusercontent.com/sugatoray/bocker/master/src/packages/bocker/docs/banner/platform-packages/bocker-backend-qemu-win32-x64_2x.png)

# @bocker/backend-qemu-win32-x64

QEMU and the Bocker VM image for the planned `qemu` machine driver of [`@sugatoray-ai/bocker`](https://www.npmjs.com/package/@sugatoray-ai/bocker) on Windows x64. It boots the same Linux VM as macOS, with the Windows Hypervisor Platform when that Windows feature is on, and with QEMU's software CPU, several times slower, when it is off. Neither needs administrator rights, and everything comes from npm, so nothing is downloaded from GitHub at install or first start. This package is not published yet: the driver that uses it is still to be written.

## Use it

Once the driver exists, install it beside Bocker, at the same version, and choose it in PowerShell:

```powershell
npm install --global @sugatoray-ai/bocker @bocker/backend-qemu-win32-x64
setx BOCKER_MACHINE_DRIVER qemu
```

## Contents

- `qemu-system-x86_64.exe`: QEMU 11.2.0 for x86-64 guests, with the `whpx` and `tcg` accelerators, user-mode networking (libslirp), the q35 machine and the virtio block, network, serial, RNG and balloon devices. glib, libslirp, PCRE2, libffi, zlib and win_iconv are linked in, so it needs no DLL beyond Windows' own.
- `share/`: SeaBIOS (`bios-256k.bin`), the option ROM that loads the kernel (`linuxboot_dma.bin`) and the APIC option ROM that QEMU loads with `whpx` (`kvmvapic.bin`), the only firmware a direct kernel boot reads.
- `vmlinuz`, `initramfs.gz` and `manifest.json`: the Bocker VM image for x86-64, the same files as in `@bocker/vm-darwin-x64`. Bocker checks them against the SHA-256 pinned in the client before use.
- `licenses/`: the licences of QEMU, the libraries in it and the image's Alpine packages, and the script, pins and device list QEMU was built with.

QEMU is licensed under the GPL, version 2, and the image holds Alpine Linux packages under the GPL and other licences. Their corresponding sources are offered from the same GitHub release as this package. `THIRD_PARTY.md` in the installed package lists the components and their licences.

## Contributing and support

Report bugs and gaps, and ask questions, in [GitHub Discussions](https://github.com/sugatoray/bocker/discussions). Only collaborators can open issues and pull requests. Read the [contributing guide](https://github.com/sugatoray/bocker/blob/master/CONTRIBUTING.md) first.
