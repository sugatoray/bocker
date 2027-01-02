# Changelog

This file lists what changed in `@bocker/darwin-arm64` itself. This package always has the same version as Bocker. For everything else in a release, read [Bocker's changelog](https://github.com/sugatoray/bocker/blob/master/src/packages/bocker/CHANGELOG.md).

## [Unreleased]

## [0.40.0] - 2027-01-02

No changes specific to this package. The `bocker` program is updated to this version.

## [0.39.0] - 2027-01-02

No changes specific to this package. The `bocker` program is updated to this version.

## [0.38.0] - 2027-01-02

No changes specific to this package. The `bocker` program is updated to this version.

## [0.37.0] - 2027-01-01

No changes specific to this package. The `bocker` program is updated to this version.

## [0.36.0] - 2027-01-01

No changes specific to this package. The `bocker` program is updated to this version.

## [0.35.0] - 2026-12-31

No changes specific to this package. The `bocker` program is updated to this version.

## [0.34.0] - 2026-12-31

### Fixed

- `bocker machine stop` asks the VM to shut down, instead of cutting its power after 30 seconds. It says so if it still has to cut the power. This needs the 0.34.0 VM image.
- Interactive containers follow the size of the terminal window.

## [0.33.1] - 2026-12-30

### Fixed

- Published ports and commands share one lasting connection to the VM, so many quick connections no longer stop it from answering. This needs the 0.33.1 VM image: run `bocker machine stop` after the update.
- The port forwarder ends when its VM is gone, even if another program now has the VM's process ID.

## [0.33.0] - 2026-12-28

### Added

- The client uses an installed `@bocker/vm-darwin-*` package by itself.
- The package includes `SECURITY.md`, which tells you how to report a vulnerability privately.

### Fixed

- The VM no longer times out after 120 seconds at startup.
- A command waits for a VM that is still booting or busy.
- The end of a connection reaches the VM, so `docker run -i` ends when its input ends.
- `bocker machine stop`, `rm --force` and `start` no longer mistake another process for the VM.
- `bocker --help` lists the VM commands while the VM is stopped.

## [0.32.0] - 2026-12-28

No changes specific to this package. The `bocker` program is updated to this version.

## [0.31.0] - 2026-12-28

### Added

- The README opens with a banner, and its installation examples are updated.

## [0.30.0] - 2026-12-27

First release on npm, with the `bocker` client and vfkit 0.6.4.
