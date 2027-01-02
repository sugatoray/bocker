# Changelog

This file lists what changed in `@bocker/vm-win32-arm64` itself. This package always has the same version as Bocker. For everything else in a release, read [Bocker's changelog](https://github.com/sugatoray/bocker/blob/master/src/packages/bocker/CHANGELOG.md).

## [Unreleased]

## [0.40.0] - 2027-01-02

No changes specific to this package. The `bocker` program in the image is updated to this version.

## [0.39.0] - 2027-01-02

No changes specific to this package. The `bocker` program in the image is updated to this version.

## [0.38.0] - 2027-01-02

No changes specific to this package. The `bocker` program in the image is updated to this version.

## [0.37.0] - 2027-01-01

No changes specific to this package. The `bocker` program in the image is updated to this version.

## [0.36.0] - 2027-01-01

No changes specific to this package. The `bocker` program in the image is updated to this version.

## [0.35.0] - 2026-12-31

No changes specific to this package. The `bocker` program in the image is updated to this version.

## [0.34.0] - 2026-12-31

### Changed

- The image contains the scripts that shut the macOS VM down. WSL doesn't run them.

## [0.33.1] - 2026-12-30

### Changed

- The README banner no longer sets `BOCKER_VM_IMAGE_SOURCE_TYPE=npm`, which isn't needed since 0.33.0.
- The image contains Alpine's `musl` 1.2.5-r14 instead of 1.2.5-r13.

### Fixed

- The bundled youki ends each line of a container's terminal with `\r\n`, as with Docker. Output no longer moves right with each line.

### Upgrading

- An existing `bocker` WSL distribution stays in use after an update. To get this image, save the images that you want to keep (`bocker save`), then run `bocker machine rm --force`. This deletes the images, containers and volumes in it. The next command imports the new version.

## [0.33.0] - 2026-12-28

### Added

- Bocker uses this package by itself once it is installed.
- The package includes `SECURITY.md`, which tells you how to report a vulnerability privately.

### Fixed

- The bundled youki has three new patches:
  - `exec` and health checks work in containers that run as another user.
  - Images that start as root and switch to another user, such as nginx and Redis, work, and so does `--group-add`.
  - Two youki processes can no longer damage a container's state file.

### Upgrading

- An existing `bocker` WSL distribution stays in use after an update. To get this image, save the images that you want to keep (`bocker save`), then run `bocker machine rm --force`. This deletes the images, containers and volumes in it. The next command imports the new version.

## [0.32.0] - 2026-12-28

### Security

- The bundled youki refuses a mount that a symlink puts on a container's `/proc`. The patch is from youki 0.9.0.

## [0.31.0] - 2026-12-28

### Added

- The README opens with a banner, and its installation examples are updated.

## [0.30.0] - 2026-12-27

First release on npm, with an Alpine Linux 3.22 root filesystem for WSL2 that holds Bocker, youki 0.8.0 and BuildKit. Before publication, this package was called `@bocker/guest-win32-arm64`.
