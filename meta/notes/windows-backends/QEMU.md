# QEMU for Windows: the trimmed build

The `qemu` backend of [the feasibility study](FEASIBILITY_STUDY.md) (tiers 1 and 4, `BOCKER_MACHINE_DRIVER=qemu`) needs QEMU on Windows and the Bocker VM image, from npm alone. This note records what was built and measured on January 1, 2027, and what it changes in the study.

## What is built

`src/packages/bocker/scripts/build-qemu-windows.sh x64` cross-compiles QEMU 11.2.0 on Ubuntu with MinGW-w64 into `native/backend-qemu-win32-x64/`. Every source is pinned in `scripts/qemu.pins`, git sources by commit and archives by SHA-256, with a second address for each where one exists.

- **Program:** `qemu-system-x86_64.exe` only, with the `whpx` and `tcg` accelerators, libslirp's user-mode network, and the devices in `scripts/qemu-devices.mak`: q35, virtio block, network, serial, RNG and balloon. No display, audio, USB, tools or plugins.
- **Libraries:** glib 2.86.3, libslirp 4.9.1, PCRE2 10.46, libffi 3.5.2, zlib 1.3.1 and win_iconv 0.0.9, all static. The program imports only Windows' own DLLs (kernel32, advapi32, msvcrt, ws2_32, iphlpapi, winmm, ole32, shell32, user32 and two `api-ms-win-core` sets).
- **Firmware:** `bios-256k.bin` (SeaBIOS), `linuxboot_dma.bin`, and `kvmvapic.bin`, which QEMU loads with `whpx` (CI's whpx try asked for it). A direct kernel boot reads nothing else once the driver passes `-vga none` and `romfile=` to virtio-net-pci.
- **Source:** QEMU's corresponding source, as built, goes to `native/qemu-source/` (40 MB), for the release to offer beside the package, as it offers the VM's sources.

## Measured sizes

| Part | Bytes |
| --- | ---: |
| `qemu-system-x86_64.exe` | 8,206,848 |
| Firmware | 263,680 |
| QEMU and firmware, gzipped | 2,952,251 |
| VM image, x64 (`vmlinuz` and `initramfs.gz`, 0.36.0) | 120,018,785 |
| Whole package as `npm pack` packs it (CI, January 1) | 122,838,973 |

The rough guess of 50 to 150 MB for QEMU alone was far too high: a trimmed, static QEMU is 3 MB to download. The VM image is 97% of the package.

## The package

`src/platform-packages/bocker-backend-qemu-win32-x64/` is `@bocker/backend-qemu-win32-x64`: QEMU, its firmware and the x64 VM image (`vmlinuz`, `initramfs.gz`, `manifest.json`, the same files as `@bocker/vm-darwin-x64`), so nothing is downloaded from GitHub at install or first start. The image goes in this package, not in `@bocker/vm-win32-x64`, because that one already holds the 108 MB `rootfs.tar.gz` for WSL, and both images together would pass the 150 MB limit in `scripts/platform-packages.cjs`.

Its README's banner image is drawn with the other banners (`skills/maint/update-banners`) once the package is published; until then the link has no image. It is a planned package (`scripts/planned-packages.cjs`): version 0.0.0, a changelog with only an Unreleased entry, and left out of `folders()`, so sync, bump, staging and publishing skip it until the driver exists. An arm64 build would add `bocker-backend-qemu-win32-arm64`, built with an aarch64 MinGW toolchain (llvm-mingw).

## Checks

- **Here (Linux):** the build runs from a clean work folder. A Linux build of the same configuration and device list, reading firmware only from the package's `share/`, booted the 0.36.0 x64 image with the software CPU and passed the whole guest self-test (`bocker-selftest: ok`) in 3 minutes 50 seconds.
- **Windows (CI, January 2, commit 80dba41):** on GitHub's Windows Server 2025 runner, the packaged `qemu-system-x86_64.exe` started, listed `whpx` and `tcg`, and booted the packaged image with the software CPU. The whole guest self-test passed (`bocker-selftest: ok`) in 4 minutes 17 seconds. `.github/workflows/bocker-qemu.yml` runs this, only by hand or with the `ci::qemu` label, never with `run-ci`.
- **Not yet:** `whpx`. The runner has no Windows Hypervisor Platform, so QEMU stopped with "WHPX: Failed to set register" there; it needs a Windows 11 machine with the feature on. Wine crashes in the cloud environment, so nothing ran on Windows from here.

## What this changes in the study

- **No vsock on Windows.** QEMU's virtio-vsock needs vhost-vsock or vhost-user, which exist only on Linux hosts. The study's `connect` for `qemu` can't return "QEMU's vsock". The bridge needs another transport: a virtio-serial port on a named pipe or loopback socket (in this build), or a port forwarded by libslirp to a guest agent that also listens on TCP.
- **No drive shares.** virtio-fs needs virtiofsd (vhost-user), and QEMU's 9p has no Windows host support, so `/mnt/c` can't come from QEMU. Files would go over the bridge, as `bocker cp` does, or through a file server in the host process.
- **Newer headers.** QEMU 11.2's WHPX code needs mingw-w64 14 headers; Ubuntu 24.04 has 11. The script adds the three WHP headers from mingw-w64 14.0.0.
- **Build traps:** meson 1.4 or newer for glib; no `-ffunction-sections` for QEMU itself (GCC 13 fails on its SEH data); `-DLIBSLIRP_STATIC`, which libslirp's `slirp.pc` leaves out; and a real `subprojects/keycodemapdb`, because QEMU's configure refuses a source tree without it.
