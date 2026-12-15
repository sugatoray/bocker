# Native runtime components

The per-platform packages (`@sugatoray-ai/bocker-linux-x64` and `@sugatoray-ai/bocker-linux-arm64`) carry the native binaries and these notices. The release includes Youki 0.8.0, a Rust implementation of the OCI runtime specification, under Apache-2.0. Its license is packaged with the binary. Bocker's patch lets Youki honor the selected cgroup manager when it configures a user namespace, so rootless execution can use its existing cgroup v2 permission fallback when no limits are requested. It also joins the user namespace before entering the other namespaces for `exec` and carries over the container seccomp configuration. The build script checks the upstream archive digest and applies the packaged patch.

- [Youki 0.8.0 source](https://github.com/youki-dev/youki/tree/v0.8.0)
- [Youki patch](scripts/youki-rootless.patch)

Youki is statically linked with Alpine's libseccomp 2.6.2-r0 build (LGPL-2.1). To rebuild with a modified library, put its musl archive for the target architecture in `usr/lib/libseccomp.a` and its pkg-config metadata in `usr/lib/pkgconfig/libseccomp.pc` under a sysroot, then set `BOCKER_LIBSECCOMP_SYSROOT` to that absolute path before running the release build script (`scripts/build-linux.sh x64` or `arm64`).

- [libseccomp 2.6.2 source and license](https://github.com/seccomp/libseccomp/tree/v2.6.2)
- [Alpine libseccomp source packaging](https://gitlab.alpinelinux.org/alpine/aports/-/tree/3.22-stable/main/libseccomp)

## Image history templates

Bocker uses the Rust crates `gtmpl` and `gtmpl_value` to render Go templates. Both are distributed under the MIT license. [Packaged license](licenses/gtmpl-MIT)

## Local registry

The registry uses `tiny_http_dh`, a maintained fork of `tiny_http`, for HTTP and HTTPS, Rustls for TLS, and `argon2` for password hashing. The packaged notices are available in the included [tiny-http license](licenses/tiny-http-MIT) and [Argon2 license](licenses/argon2-MIT).
