# Changelog

This file lists what changed in `@bocker/linux-arm64` itself. This package always has the same version as Bocker. For everything else in a release, read [Bocker's changelog](https://github.com/sugatoray/bocker/blob/master/src/packages/bocker/CHANGELOG.md).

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

No changes specific to this package. The `bocker` program is updated to this version.

## [0.33.1] - 2026-12-30

### Fixed

- The bundled youki ends each line of a container's terminal with `\r\n`, as with Docker. Output no longer moves right with each line.

## [0.33.0] - 2026-12-28

### Added

- The package includes `SECURITY.md`, which tells you how to report a vulnerability privately.

### Fixed

- The bundled youki has three new patches:
  - `exec` and health checks work in containers that run as another user.
  - Images that start as root and switch to another user, such as nginx and Redis, work, and so does `--group-add`.
  - Two youki processes can no longer damage a container's state file.

## [0.32.0] - 2026-12-28

### Security

- The bundled youki refuses a mount that a symlink puts on a container's `/proc`. The patch is from youki 0.9.0.

## [0.31.0] - 2026-12-28

### Added

- The README opens with a banner, and its installation examples are updated.

## [0.30.0] - 2026-12-27

First release on npm, with the `bocker` program and the youki 0.8.0 runtime.
