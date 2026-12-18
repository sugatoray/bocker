# Native runtime components

The per-platform packages carry the native binaries and these notices. The Linux packages (`@sugatoray-ai/bocker-linux-x64` and `@sugatoray-ai/bocker-linux-arm64`) also carry Youki; the macOS and Windows packages are described [below](#macos-and-windows-packages). The release includes Youki 0.8.0, a Rust implementation of the OCI runtime specification, under Apache-2.0. Its license is packaged with the binary. Bocker's patch lets Youki honor the selected cgroup manager when it configures a user namespace, so rootless execution can use its existing cgroup v2 permission fallback when no limits are requested. It also joins the user namespace before entering the other namespaces for `exec` and carries over the container seccomp configuration. The build script checks the upstream archive digest and applies the packaged patch.

- [Youki 0.8.0 source](https://github.com/youki-dev/youki/tree/v0.8.0)
- [Youki patch](scripts/youki-rootless.patch)

Youki is statically linked with Alpine's libseccomp 2.6.2-r0 build (LGPL-2.1). To rebuild with a modified library, put its musl archive for the target architecture in `usr/lib/libseccomp.a` and its pkg-config metadata in `usr/lib/pkgconfig/libseccomp.pc` under a sysroot, then set `BOCKER_LIBSECCOMP_SYSROOT` to that absolute path before running the release build script (`scripts/build-linux.sh x64` or `arm64`).

- [libseccomp 2.6.2 source and license](https://github.com/seccomp/libseccomp/tree/v2.6.2)
- [Alpine libseccomp source packaging](https://gitlab.alpinelinux.org/alpine/aports/-/tree/3.22-stable/main/libseccomp)

## macOS and Windows packages

`@sugatoray-ai/bocker-darwin-arm64`, `-darwin-x64`, `-win32-x64` and `-win32-arm64` carry the Bocker client, which leaves out the Linux engine (and with it Youki, the history templates and the registry below) and runs containers in the Bocker VM. The Windows packages hold only `bocker.exe`. The Windows on Arm build (target `aarch64-pc-windows-gnullvm`) statically links LLVM's libunwind and compiler-rt, under the Apache License 2.0 with LLVM Exceptions, which needs no notice for binaries. The macOS packages also carry an unmodified vfkit release under the Apache License 2.0, with its `LICENSE` as `vfkit-LICENSE`: one universal binary for arm64 and x86-64, signed by the vfkit project, at the version in [`scripts/vfkit.pins`](scripts/vfkit.pins). `scripts/fetch-vfkit.sh` checks the binary and licence against the pinned digests. vfkit is a Go program that includes Go's standard library (BSD-3-Clause) and the modules its `go.mod` names at the same tag, each under its own licence.

- [vfkit 0.6.4 source](https://github.com/crc-org/vfkit/tree/v0.6.4)

## Image history templates

Bocker uses the Rust crates `gtmpl` and `gtmpl_value` to render Go templates. Both are distributed under the MIT license. [Packaged license](licenses/gtmpl-MIT)

## Local registry

The registry uses `tiny_http_dh`, a maintained fork of `tiny_http`, for HTTP and HTTPS, Rustls for TLS, and `argon2` for password hashing. The packaged notices are available in the included [tiny-http license](licenses/tiny-http-MIT) and [Argon2 license](licenses/argon2-MIT).

## Guest image

The guest image from `scripts/build-guest.sh` ships as GitHub release assets and in the `@sugatoray-ai/bocker-guest-<platform>` packages, which people install on request; each of those carries this section as its `THIRD_PARTY.md`. It contains Alpine Linux 3.22 packages under their own licences, including the Linux kernel and BusyBox (GPL-2.0), musl (MIT), e2fsprogs (GPL-2.0 and LGPL), nftables (GPL-2.0) and shadow (BSD-3-Clause). [`guest/alpine-x86_64.lock`](guest/alpine-x86_64.lock) and [`guest/alpine-aarch64.lock`](guest/alpine-aarch64.lock) name every package and version, and the image keeps Alpine's package database in `/lib/apk/db/installed`, which records each package's licence. Their sources are Alpine's packaging at those versions:

The image also carries Youki and the same BuildKit and RootlessKit binaries as the BuildKit packages, plus `buildctl` from the BuildKit release. Their licences are in `/usr/share/licenses/youki/LICENSE`, `/usr/share/licenses/buildkit/LICENSE` and `/usr/share/licenses/rootlesskit/LICENSE`.

- [Alpine aports 3.22](https://gitlab.alpinelinux.org/alpine/aports/-/tree/3.22-stable)
- [Alpine source archives](https://dl-cdn.alpinelinux.org/alpine/v3.22/)

Each guest image release carries `bocker-guest-sources.tar`, the corresponding sources of every package in the image (Alpine's packaging at the commit that built it and the source archives it names) and of libseccomp, from `scripts/guest-release.py`; `bocker-guest-sources.json` lists them with their licences. [`guest/sources.extra`](guest/sources.extra) adds libseccomp, which the image's package database doesn't list because youki links it.

## BuildKit packages

`@sugatoray-ai/bocker-buildkit-linux-x64` and `-linux-arm64`, which people install on request, carry unmodified release binaries under the Apache License 2.0: `buildkitd` from BuildKit and `rootlesskit` from RootlessKit, at the versions in [`scripts/buildkit.pins`](scripts/buildkit.pins), with each project's `LICENSE`. `scripts/fetch-buildkit.sh` checks every archive and licence against the pinned digests. Both are statically linked Go programs that include Go's standard library (BSD-3-Clause) and the modules each project vendors, whose licences are in its `vendor/` directory at the same tag. Each package's own `THIRD_PARTY.md` links the exact source.

- [BuildKit 0.35.2 source](https://github.com/moby/buildkit/tree/v0.35.2)
- [RootlessKit 2.3.6 source](https://github.com/rootless-containers/rootlesskit/tree/v2.3.6)
