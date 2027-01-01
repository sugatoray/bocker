# Native runtime components

The per-platform packages carry the native binaries and these notices. The Linux packages (`@bocker/linux-x64` and `@bocker/linux-arm64`) also carry Youki; the macOS and Windows packages are described [below](#macos-and-windows-packages). The release includes Youki 0.8.0, a Rust implementation of the OCI runtime specification, under Apache-2.0. Its license is packaged with the binary. Bocker's patch lets Youki honor the selected cgroup manager when it configures a user namespace, so rootless execution can use its existing cgroup v2 permission fallback when no limits are requested. It also joins the user namespace before entering the other namespaces for `exec` and carries over the container seccomp configuration. A second patch is a fix from Youki 0.9.0: it refuses a mount whose target is a symlink to `/proc`. A third patch, by Bocker, replaces the container state file at once, so that two Youki processes cannot garble it. A fourth, also by Bocker, lets `exec` enter a rootless container that runs as another user. The build script checks the upstream archive digest and applies the packaged patches.

- [Youki 0.8.0 source](https://github.com/youki-dev/youki/tree/v0.8.0) and [its licence](https://github.com/youki-dev/youki/blob/v0.8.0/LICENSE), packaged as `youki-LICENSE`
- [Youki patch](scripts/youki-rootless.patch) by Bocker
- [Youki `/proc` mount patch](scripts/youki-proc-mounts.patch), from [Youki commit cf29d478](https://github.com/youki-dev/youki/commit/cf29d478f0d2ecae20b2cae3d29aef83990e8ead)
- [Youki state file patch](scripts/youki-state-file.patch), [`exec` patch](scripts/youki-exec-user.patch), [`setgroups` patch](scripts/youki-setgroups.patch) and [terminal newline patch](scripts/youki-terminal-newlines.patch) by Bocker

Each platform package's `licenses/` folder holds the licence texts of everything compiled into its binaries. [`scripts/licenses.py`](scripts/licenses.py) downloads them from each component's source when the package is built. Each folder's `README.md` lists every component with its licence, a link to its source and links to its packaged licence files:

- [`licenses/bocker/README.md`](licenses/bocker/README.md): the Rust crates in `bocker`, from each crate's published source on [crates.io](https://crates.io), and Rust's standard library, from [rust-lang/rust](https://github.com/rust-lang/rust) at the compiler's commit
- [`licenses/youki/README.md`](licenses/youki/README.md) (Linux): Youki's crates, Rust's standard library and libseccomp
- [`licenses/vfkit/README.md`](licenses/vfkit/README.md) (macOS): the Go modules in vfkit, from the Go module proxy, and Go's standard library, from [golang/go](https://github.com/golang/go)
- [`licenses/zig/README.md`](licenses/zig/README.md) (Windows): the mingw-w64 runtime, LLVM's libunwind (Windows on Arm) and compiler-rt, which zig links in, from zig's own copy of each source

Youki is statically linked with Alpine's libseccomp 2.6.2-r0 build (LGPL-2.1). To rebuild with a modified library, put its musl archive for the target architecture in `usr/lib/libseccomp.a` and its pkg-config metadata in `usr/lib/pkgconfig/libseccomp.pc` under a sysroot, then set `BOCKER_LIBSECCOMP_SYSROOT_PATH` to that absolute path before running the release build script (`scripts/build-linux.sh x64` or `arm64`).

- [libseccomp 2.6.2 source](https://github.com/seccomp/libseccomp/tree/v2.6.2) and [its licence](https://github.com/seccomp/libseccomp/blob/v2.6.2/LICENSE), packaged as [`licenses/youki/libseccomp-2.6.2/LICENSE`](licenses/youki/libseccomp-2.6.2/LICENSE)
- [Alpine libseccomp source packaging](https://gitlab.alpinelinux.org/alpine/aports/-/tree/3.22-stable/main/libseccomp)

## macOS and Windows packages

`@bocker/darwin-arm64`, `-darwin-x64`, `-win32-x64` and `-win32-arm64` carry the Bocker client, which leaves out the Linux engine (and with it Youki, the history templates and the registry below) and runs containers in the Bocker VM. The Windows packages hold only `bocker.exe`. The Windows on Arm build (target `aarch64-pc-windows-gnullvm`) statically links LLVM's libunwind and compiler-rt, under the Apache License 2.0 with LLVM Exceptions, and both Windows builds include mingw-w64's runtime startup code. Their licence texts are in [`licenses/zig/`](licenses/zig/README.md). The macOS packages also carry an unmodified vfkit release under the Apache License 2.0, with [its `LICENSE`](https://github.com/crc-org/vfkit/blob/v0.6.4/LICENSE) as `vfkit-LICENSE`: one universal binary for arm64 and x86-64, signed by the vfkit project, at the version in [`scripts/vfkit.pins`](scripts/vfkit.pins). `scripts/fetch-vfkit.sh` checks the binary and licence against the pinned digests. vfkit is a Go program that includes Go's standard library (BSD-3-Clause) and the modules its `go.mod` names at the same tag, each under its own licence; their licence texts are in [`licenses/vfkit/`](licenses/vfkit/README.md).

- [vfkit 0.6.4 source](https://github.com/crc-org/vfkit/tree/v0.6.4)

## Image history templates

Bocker uses the Rust crates [`gtmpl`](https://crates.io/crates/gtmpl) and [`gtmpl_value`](https://crates.io/crates/gtmpl_value) to render Go templates. Both are distributed under the MIT license; their licence texts are with the other crates' in [`licenses/bocker/`](licenses/bocker/README.md).

## Browser interface

`bocker ui` shows its VM shell with [xterm.js](https://github.com/xtermjs/xterm.js): `@xterm/xterm` 6.0.0 and `@xterm/addon-fit` 0.11.0, unchanged from npm. The licence is MIT:

> Copyright (c) 2017-2019, The xterm.js authors (https://github.com/xtermjs/xterm.js)
> Copyright (c) 2014-2016, SourceLair Private Company (https://www.sourcelair.com)
> Copyright (c) 2012-2013, Christopher Jeffrey (https://github.com/chjj/)
>
> Permission is hereby granted, free of charge, to any person obtaining a copy
> of this software and associated documentation files (the "Software"), to deal
> in the Software without restriction, including without limitation the rights
> to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
> copies of the Software, and to permit persons to whom the Software is
> furnished to do so, subject to the following conditions:
>
> The above copyright notice and this permission notice shall be included in
> all copies or substantial portions of the Software.
>
> THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
> IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
> FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
> AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
> LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
> OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN
> THE SOFTWARE.

The themes of `bocker ui` and of the registry dashboard have these fonts, the Latin files unchanged from npm: `@fontsource-variable/bricolage-grotesque` 6.0.3, `@fontsource-variable/public-sans` 6.0.2, `@fontsource-variable/jetbrains-mono` 6.0.2 and `@fontsource/ibm-plex-mono` 6.0.2. The licence is the SIL Open Font License 1.1:

> Copyright 2022 The Bricolage Grotesque Project Authors (https://github.com/ateliertriay/bricolage)
> Copyright 2015 The Public Sans Project Authors (https://github.com/uswds/public-sans)
> Copyright 2020 The JetBrains Mono Project Authors (https://github.com/JetBrains/JetBrainsMono)
> Copyright © 2017 IBM Corp. with Reserved Font Name "Plex"
>
> -----------------------------------------------------------
> SIL OPEN FONT LICENSE Version 1.1 - 26 February 2007
> -----------------------------------------------------------
>
> PREAMBLE
> The goals of the Open Font License (OFL) are to stimulate worldwide
> development of collaborative font projects, to support the font creation
> efforts of academic and linguistic communities, and to provide a free and
> open framework in which fonts may be shared and improved in partnership
> with others.
>
> The OFL allows the licensed fonts to be used, studied, modified and
> redistributed freely as long as they are not sold by themselves. The
> fonts, including any derivative works, can be bundled, embedded,
> redistributed and/or sold with any software provided that any reserved
> names are not used by derivative works. The fonts and derivatives,
> however, cannot be released under any other type of license. The
> requirement for fonts to remain under this license does not apply
> to any document created using the fonts or their derivatives.
>
> DEFINITIONS
> "Font Software" refers to the set of files released by the Copyright
> Holder(s) under this license and clearly marked as such. This may
> include source files, build scripts and documentation.
>
> "Reserved Font Name" refers to any names specified as such after the
> copyright statement(s).
>
> "Original Version" refers to the collection of Font Software components as
> distributed by the Copyright Holder(s).
>
> "Modified Version" refers to any derivative made by adding to, deleting,
> or substituting -- in part or in whole -- any of the components of the
> Original Version, by changing formats or by porting the Font Software to a
> new environment.
>
> "Author" refers to any designer, engineer, programmer, technical
> writer or other person who contributed to the Font Software.
>
> PERMISSION & CONDITIONS
> Permission is hereby granted, free of charge, to any person obtaining
> a copy of the Font Software, to use, study, copy, merge, embed, modify,
> redistribute, and sell modified and unmodified copies of the Font
> Software, subject to the following conditions:
>
> 1) Neither the Font Software nor any of its individual components,
> in Original or Modified Versions, may be sold by itself.
>
> 2) Original or Modified Versions of the Font Software may be bundled,
> redistributed and/or sold with any software, provided that each copy
> contains the above copyright notice and this license. These can be
> included either as stand-alone text files, human-readable headers or
> in the appropriate machine-readable metadata fields within text or
> binary files as long as those fields can be easily viewed by the user.
>
> 3) No Modified Version of the Font Software may use the Reserved Font
> Name(s) unless explicit written permission is granted by the corresponding
> Copyright Holder. This restriction only applies to the primary font name as
> presented to the users.
>
> 4) The name(s) of the Copyright Holder(s) or the Author(s) of the Font
> Software shall not be used to promote, endorse or advertise any
> Modified Version, except to acknowledge the contribution(s) of the
> Copyright Holder(s) and the Author(s) or with their explicit written
> permission.
>
> 5) The Font Software, modified or unmodified, in part or in whole,
> must be distributed entirely under this license, and must not be
> distributed under any other license. The requirement for fonts to
> remain under this license does not apply to any document created
> using the Font Software.
>
> TERMINATION
> This license becomes null and void if any of the above conditions are
> not met.
>
> DISCLAIMER
> THE FONT SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND,
> EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO ANY WARRANTIES OF
> MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT
> OF COPYRIGHT, PATENT, TRADEMARK, OR OTHER RIGHT. IN NO EVENT SHALL THE
> COPYRIGHT HOLDER BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY,
> INCLUDING ANY GENERAL, SPECIAL, INDIRECT, INCIDENTAL, OR CONSEQUENTIAL
> DAMAGES, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING
> FROM, OUT OF THE USE OR INABILITY TO USE THE FONT SOFTWARE OR FROM
> OTHER DEALINGS IN THE FONT SOFTWARE.

## Local registry

The registry uses `tiny_http_dh`, a maintained fork of `tiny_http`, for HTTP and HTTPS, Rustls for TLS, `rcgen` for the certificate of `bocker registry https`, and `argon2` for password hashing. Their sources are [`tiny_http_dh`](https://crates.io/crates/tiny_http_dh), [`rustls`](https://crates.io/crates/rustls), [`rcgen`](https://crates.io/crates/rcgen) and [`argon2`](https://crates.io/crates/argon2), and their licence texts are in [`licenses/bocker/`](licenses/bocker/README.md).

## VM image

The VM image from `scripts/build-guest.sh` ships as GitHub release assets and in the `@bocker/vm-<platform>` packages, which people install on request; each of those carries this section as its `THIRD_PARTY.md`. It contains Alpine Linux 3.22 packages under their own licences, including the Linux kernel and BusyBox (GPL-2.0), musl (MIT), e2fsprogs (GPL-2.0 and LGPL), nftables (GPL-2.0) and shadow (BSD-3-Clause). [`guest/alpine-x86_64.lock`](guest/alpine-x86_64.lock) and [`guest/alpine-aarch64.lock`](guest/alpine-aarch64.lock) name every package and version, and the image keeps Alpine's package database in `/lib/apk/db/installed`, which records each package's licence. Their sources are Alpine's packaging at those versions:

- [Alpine aports 3.22](https://gitlab.alpinelinux.org/alpine/aports/-/tree/3.22-stable)
- [Alpine source archives](https://dl-cdn.alpinelinux.org/alpine/v3.22/)

The image also carries `bocker`, Youki and the same BuildKit and RootlessKit binaries as the BuildKit packages, plus `buildctl` from the BuildKit release. Their licences are in `/usr/share/licenses/youki/LICENSE` ([source](https://github.com/youki-dev/youki/blob/v0.8.0/LICENSE)), `/usr/share/licenses/buildkit/LICENSE` ([source](https://github.com/moby/buildkit/blob/v0.35.2/LICENSE)) and `/usr/share/licenses/rootlesskit/LICENSE` ([source](https://github.com/rootless-containers/rootlesskit/blob/v2.3.6/LICENSE)). The licence texts of everything compiled into them are in `/usr/share/licenses/bocker-guest/`.

Each VM image package carries the licence texts in its `licenses/` folder, which [`scripts/licenses.py`](scripts/licenses.py) collects from each component's source. Each folder's `README.md` lists every component with its licence, a link to its source and links to its packaged licence files:

- [`licenses/alpine/README.md`](licenses/alpine/README.md): every Alpine package in the image, with licence files from the upstream source archives and aports folders in `bocker-vm-sources.tar`
- [`licenses/bocker/README.md`](licenses/bocker/README.md): the Rust crates in `bocker`
- [`licenses/youki/README.md`](licenses/youki/README.md): Youki's crates and libseccomp
- [`licenses/buildkitd/README.md`](licenses/buildkitd/README.md), [`licenses/buildctl/README.md`](licenses/buildctl/README.md) and [`licenses/rootlesskit/README.md`](licenses/rootlesskit/README.md): the Go modules in each binary

Each VM image release carries `bocker-vm-sources.tar`, the corresponding sources of every package in the image (Alpine's packaging at the commit that built it and the source archives it names) and of libseccomp, from `scripts/guest-release.py`; `bocker-vm-sources.json` lists them with their licences. [`guest/sources.extra`](guest/sources.extra) adds libseccomp, which the image's package database doesn't list because youki links it.

## BuildKit packages

`@bocker/buildkit-linux-x64` and `-linux-arm64`, which people install on request, carry unmodified release binaries under the Apache License 2.0: `buildkitd` from BuildKit and `rootlesskit` from RootlessKit, at the versions in [`scripts/buildkit.pins`](scripts/buildkit.pins), with each project's `LICENSE` ([BuildKit](https://github.com/moby/buildkit/blob/v0.35.2/LICENSE), [RootlessKit](https://github.com/rootless-containers/rootlesskit/blob/v2.3.6/LICENSE)). `scripts/fetch-buildkit.sh` checks every archive and licence against the pinned digests. Both are statically linked Go programs that include Go's standard library (BSD-3-Clause) and the modules each project vendors, whose licences are in its `vendor/` directory at the same tag. Each package's `licenses/` folder holds those licence texts, which `scripts/licenses.py` collects from BuildKit's source archive and the Go module proxy, and its own `THIRD_PARTY.md` links them and their sources.

- [BuildKit 0.35.2 source](https://github.com/moby/buildkit/tree/v0.35.2)
- [RootlessKit 2.3.6 source](https://github.com/rootless-containers/rootlesskit/tree/v2.3.6)
