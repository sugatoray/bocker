#!/bin/sh
# Build the Bocker client for macOS or Windows into native/<platform>/. These
# builds leave out the Linux engine: every container command runs in the
# Bocker VM. npm itself never runs this script on installation.
#
# macOS binaries link against the macOS SDK, so build them on a Mac. The
# Windows binary is cross-built with cargo-zigbuild (and zig) on any host.
set -eu

case "${1:-}" in
darwin-arm64) target=aarch64-apple-darwin ;;
darwin-x64) target=x86_64-apple-darwin ;;
win32-x64) target=x86_64-pc-windows-gnu ;;
win32-arm64) target=aarch64-pc-windows-gnullvm ;;
*) echo "usage: scripts/build-desktop.sh darwin-arm64|darwin-x64|win32-x64|win32-arm64" >&2; exit 2 ;;
esac
key=$1

here=$(cd "$(dirname "$0")" && pwd)
project=$(dirname "$here")
root=${BOCKER_PACKAGE_ROOT_PATH:-$project}

case "$key" in
darwin-*)
    if [ "$(uname -s)" != Darwin ]; then
        echo "macOS binaries link against the macOS SDK; build $key on a Mac." >&2
        exit 1
    fi
    build="cargo build"
    executable=bocker
    ;;
win32-*)
    if ! command -v cargo-zigbuild >/dev/null; then
        echo "Building $key needs cargo-zigbuild and zig: uv run --group build scripts/build-desktop.sh $key" >&2
        exit 1
    fi
    build="cargo zigbuild"
    executable=bocker.exe
    ;;
esac

(cd "$project" && $build --locked --release --target "$target" --target-dir "$project/target")
destination="$root/native/$key"
mkdir -p "$destination"
install -m 755 "$project/target/$target/release/$executable" "$destination/$executable"
# The licence texts of everything in the binary, from each component's source.
# BOCKER_LICENSES_PY_PATH is for tests.
licenses=${BOCKER_LICENSES_PY_PATH:-$here/licenses.py}
rm -rf "$destination/licenses"
python3 -I "$licenses" rust "$project/Cargo.toml" "$target" "$destination/licenses/bocker"
case "$key" in
win32-*) python3 -I "$licenses" zig "$destination/licenses/zig" --target "$target" ;;
esac
case "$key" in
darwin-*) sh "$here/fetch-vfkit.sh" "$key" ;;
esac
echo "Built $destination/$executable"
