#!/bin/sh
# Build release binaries. npm itself never runs this script on installation.
set -eu

cd "$(dirname "$0")/.."
project=$PWD
staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT
target=x86_64-unknown-linux-musl

if [ -z "${CC_x86_64_unknown_linux_musl:-}" ] && ! command -v x86_64-linux-musl-gcc >/dev/null; then
    if command -v musl-gcc >/dev/null; then
        export CC_x86_64_unknown_linux_musl=musl-gcc
    fi
fi

download() {
    curl -fsSL "$1" -o "$3"
    printf '%s  %s\n' "$2" "$3" | sha256sum -c
}

download https://codeload.github.com/youki-dev/youki/tar.gz/refs/tags/v0.8.0 \
    4ee4affa6518c87ca657b30b3f71162886c3ea1729e052a5d0887b3920268080 "$staging/source.tgz"
mkdir "$staging/source" "$staging/sysroot"
tar -xzf "$staging/source.tgz" -C "$staging/source" --strip-components=1
patch -d "$staging/source" -p1 < scripts/youki-rootless.patch

if [ -n "${BOCKER_LIBSECCOMP_SYSROOT:-}" ]; then
    sysroot=$BOCKER_LIBSECCOMP_SYSROOT
else
    sysroot="$staging/sysroot"
    alpine=https://dl-cdn.alpinelinux.org/alpine/v3.22/main/x86_64
    download "$alpine/libseccomp-static-2.6.2-r0.apk" \
        c62bf82a706fe10df7429ede7451f8b7a95d19b08c0faf309da2565011e4eea2 "$staging/static.apk"
    download "$alpine/libseccomp-dev-2.6.2-r0.apk" \
        f5a3680d0c3f51fe40186df9f5bd19538a6c2b8ffa33e839da130ab371d02714 "$staging/dev.apk"
    tar -xzf "$staging/static.apk" -C "$sysroot" usr/lib/libseccomp.a
    tar -xzf "$staging/dev.apk" -C "$sysroot" usr/lib/pkgconfig/libseccomp.pc
fi

(
    cd "$staging/source"
    export PKG_CONFIG_SYSROOT_DIR="$sysroot" PKG_CONFIG_LIBDIR="$sysroot/usr/lib/pkgconfig"
    export PKG_CONFIG_ALLOW_CROSS=1 LIBSECCOMP_LINK_TYPE=static LIBSECCOMP_LIB_PATH="$sysroot/usr/lib"
    cargo +stable build --locked --release --target "$target" --target-dir "$staging/target" -p youki --features v2,seccomp
)
cargo +stable build --locked --release --target "$target" --target-dir "$project/target"
destination="$project/native/linux-x64"
mkdir -p "$destination"
install -m 755 "$project/target/$target/release/bocker" "$destination/bocker"
install -m 755 "$staging/target/$target/release/youki" "$destination/youki"
install -m 644 "$staging/source/LICENSE" "$destination/youki-LICENSE"
