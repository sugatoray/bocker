#!/bin/sh
# Build release binaries for one Linux architecture into native/linux-<arch>/.
# npm itself never runs this script on installation.
set -eu

usage() {
    echo "usage: scripts/build-linux.sh x64|arm64" >&2
    exit 2
}

case "${1:-}" in
x64)
    target=x86_64-unknown-linux-musl
    alpine_arch=x86_64
    seccomp_static=c62bf82a706fe10df7429ede7451f8b7a95d19b08c0faf309da2565011e4eea2
    seccomp_dev=f5a3680d0c3f51fe40186df9f5bd19538a6c2b8ffa33e839da130ab371d02714
    ;;
arm64)
    target=aarch64-unknown-linux-musl
    alpine_arch=aarch64
    seccomp_static=01d43ad778823615956eeb9bd6fa83bf1ccb46b712f51cce79fa653762a4f3d7
    seccomp_dev=3f27d1b3c993678f0914cc2513921fab0e2684c6777fccc537b2182c6347247f
    ;;
*)
    usage
    ;;
esac
arch=$1

cd "$(dirname "$0")/.."
project=$PWD
staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT

# The Rust of the repository's rust-toolchain.toml. It is named explicitly,
# because youki has a file of its own that must not choose. The npm package has
# none, and could be installed in a project with another one: there it is stable.
toolchain=stable
if [ -d ../../platform-packages ] && [ -f ../../../rust-toolchain.toml ]; then
    toolchain=$(sed -n 's/^channel = "\([^"]*\)".*/\1/p' ../../../rust-toolchain.toml)
fi

# Pick a C compiler for the target: an explicit CC_<target>, a musl cross
# compiler, musl-gcc on x86-64 hosts, or cargo-zigbuild for cross builds.
target_var=$(echo "$target" | tr - _)
cross_prefix=${target%%-*}-linux-musl
build="cargo +$toolchain build"
if eval "[ -z \"\${CC_${target_var}:-}\" ]" && ! command -v "$cross_prefix-gcc" >/dev/null; then
    if [ "$arch" = x64 ] && [ "$(uname -m)" = x86_64 ] && command -v musl-gcc >/dev/null; then
        export CC_x86_64_unknown_linux_musl=musl-gcc
    elif command -v cargo-zigbuild >/dev/null; then
        build="cargo +$toolchain zigbuild"
    else
        echo "No C compiler for $target. Install $cross_prefix-gcc, set CC_${target_var}, or install cargo-zigbuild and zig." >&2
        exit 1
    fi
fi

# Fetch $1 to $3 and check its SHA-256 against $2. A local copy given in $4
# is checked the same way.
download() {
    if [ -n "${4:-}" ]; then
        cp "$4" "$3"
    else
        curl -fsSL "$1" -o "$3"
    fi
    printf '%s  %s\n' "$2" "$3" | sha256sum -c
}

# BOCKER_YOUKI_BUILD_PATH may name a youki that scripts/youki-build.sh packed. It
# is used only if it was built from this same script and these same patches.
prebuilt=$staging/prebuilt
if [ -n "${BOCKER_YOUKI_BUILD_PATH:-}" ]; then
    sh scripts/youki-build.sh unpack "$arch" "$BOCKER_YOUKI_BUILD_PATH" "$prebuilt"
else
    # BOCKER_YOUKI_ARCHIVE_PATH may name a local copy of the archive, for hosts that
    # can't reach codeload.github.com. `git archive` of the v0.8.0 tag through
    # `gzip -cn` reproduces it byte for byte.
    download https://codeload.github.com/youki-dev/youki/tar.gz/refs/tags/v0.8.0 \
        4ee4affa6518c87ca657b30b3f71162886c3ea1729e052a5d0887b3920268080 "$staging/source.tgz" \
        "${BOCKER_YOUKI_ARCHIVE_PATH:-}"
    mkdir "$staging/source" "$staging/sysroot"
    tar -xzf "$staging/source.tgz" -C "$staging/source" --strip-components=1
    for change in rootless proc-mounts state-file exec-user setgroups terminal-newlines; do
        patch -d "$staging/source" -p1 < "scripts/youki-$change.patch"
    done

    if [ -n "${BOCKER_LIBSECCOMP_SYSROOT_PATH:-}" ]; then
        sysroot=$BOCKER_LIBSECCOMP_SYSROOT_PATH
    else
        sysroot="$staging/sysroot"
        alpine=https://dl-cdn.alpinelinux.org/alpine/v3.22/main/$alpine_arch
        download "$alpine/libseccomp-static-2.6.2-r0.apk" "$seccomp_static" "$staging/static.apk"
        download "$alpine/libseccomp-dev-2.6.2-r0.apk" "$seccomp_dev" "$staging/dev.apk"
        tar -xzf "$staging/static.apk" -C "$sysroot" usr/lib/libseccomp.a
        tar -xzf "$staging/dev.apk" -C "$sysroot" usr/lib/pkgconfig/libseccomp.pc
    fi

    (
        cd "$staging/source"
        export PKG_CONFIG_SYSROOT_DIR="$sysroot" PKG_CONFIG_LIBDIR="$sysroot/usr/lib/pkgconfig"
        export PKG_CONFIG_ALLOW_CROSS=1 LIBSECCOMP_LINK_TYPE=static LIBSECCOMP_LIB_PATH="$sysroot/usr/lib"
        $build --locked --release --target "$target" --target-dir "$staging/target" -p youki --features v2,seccomp
    )
fi
$build --locked --release --target "$target" --target-dir "$project/target"
destination="$project/native/linux-$arch"
mkdir -p "$destination"
install -m 755 "$project/target/$target/release/bocker" "$destination/bocker"
if [ -d "$prebuilt" ]; then
    install -m 755 "$prebuilt/youki" "$destination/youki"
    install -m 644 "$prebuilt/youki-LICENSE" "$destination/youki-LICENSE"
else
    install -m 755 "$staging/target/$target/release/youki" "$destination/youki"
    install -m 644 "$staging/source/LICENSE" "$destination/youki-LICENSE"
fi

# The licence texts of everything in the two binaries, from each component's
# source. youki links libseccomp too. BOCKER_LICENSES_PY_PATH is for tests.
licenses=${BOCKER_LICENSES_PY_PATH:-$project/scripts/licenses.py}
rustc=$(rustup which --toolchain "$toolchain" rustc 2>/dev/null || command -v rustc)
rm -rf "$destination/licenses"
RUSTC=$rustc python3 -I "$licenses" rust "$project/Cargo.toml" "$target" "$destination/licenses/bocker"
if [ -d "$prebuilt" ]; then
    cp -R "$prebuilt/licenses/youki" "$destination/licenses/youki"
else
    RUSTC=$rustc python3 -I "$licenses" rust "$staging/source/Cargo.toml" "$target" "$destination/licenses/youki" --package youki --features v2,seccomp \
        --source https://github.com/youki-dev/youki/tree/v0.8.0 \
        --extra libseccomp 2.6.2 LGPL-2.1-only https://raw.githubusercontent.com/seccomp/libseccomp/v2.6.2/LICENSE 102900208eef27b766380135906d431dba87edaa7ec6aa72e6ebd3dd67f3a97b
fi
