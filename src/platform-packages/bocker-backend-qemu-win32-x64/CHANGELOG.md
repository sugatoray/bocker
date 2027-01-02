# Changelog

This file lists what changed in `@bocker/backend-qemu-win32-x64` itself. This package is planned and not published yet; once it is, it will always have the same version as Bocker. For everything else in a release, read [Bocker's changelog](https://github.com/sugatoray/bocker/blob/master/src/packages/bocker/CHANGELOG.md).

## [Unreleased]

### Added

- The first build: QEMU 11.2.0's `qemu-system-x86_64.exe` with the Windows Hypervisor Platform accelerator and the software CPU, user-mode networking, the q35 machine and the virtio devices the Bocker VM uses, and the SeaBIOS firmware a direct kernel boot reads. Every library is linked in, so it needs only Windows' own DLLs.
- The Bocker VM image for x86-64 (`vmlinuz`, `initramfs.gz`, `manifest.json`), so the driver needs no download from GitHub.
