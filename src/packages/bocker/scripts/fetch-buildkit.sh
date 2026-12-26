#!/bin/sh
# Fetch the pinned BuildKit and RootlessKit releases for one architecture into
# native/buildkit-linux-<arch>/, checking each download against
# scripts/buildkit.pins. scripts/stage-buildkit-package.cjs packs them for npm,
# and scripts/build-guest.sh puts them in the guest image.
#
# Local copies instead of downloads: BOCKER_BUILDKIT_ARCHIVE_PATH,
# BOCKER_BUILDKIT_LICENSE_PATH, BOCKER_ROOTLESSKIT_ARCHIVE_PATH, BOCKER_ROOTLESSKIT_LICENSE_PATH.
# BOCKER_BUILDKIT_PINS_PATH and BOCKER_PACKAGE_ROOT_PATH are for tests.
set -eu

case "${1:-}" in
x64) buildkit_arch=amd64 rootlesskit_arch=x86_64 ;;
arm64) buildkit_arch=arm64 rootlesskit_arch=aarch64 ;;
*) echo "usage: scripts/fetch-buildkit.sh x64|arm64" >&2; exit 2 ;;
esac
arch=$1

here=$(cd "$(dirname "$0")" && pwd)
root=${BOCKER_PACKAGE_ROOT_PATH:-$(dirname "$here")}
pins=${BOCKER_BUILDKIT_PINS_PATH:-$here/buildkit.pins}
. "$pins"
eval "buildkit_sum=\$buildkit_$buildkit_arch"
eval "rootlesskit_sum=\$rootlesskit_$rootlesskit_arch"
cache=${BOCKER_BUILDKIT_CACHE_PATH:-${XDG_CACHE_HOME:-$HOME/.cache}/bocker-buildkit}

# get VARIABLE URL NAME: the local copy VARIABLE names, or a cached download.
get() {
    eval "local_copy=\${$1:-}"
    if [ -n "$local_copy" ]; then
        echo "$local_copy"
        return
    fi
    mkdir -p "$cache"
    if [ ! -f "$cache/$3" ]; then
        curl -fsSL "$2" -o "$cache/$3.part"
        mv "$cache/$3.part" "$cache/$3"
    fi
    echo "$cache/$3"
}

# check FILE DIGEST LABEL
check() {
    actual=$(sha256sum "$1" | cut -d ' ' -f 1)
    if [ "$actual" != "$2" ]; then
        echo "$3 does not match its pinned SHA-256 $2 (got $actual): $1" >&2
        exit 1
    fi
}

buildkit_name=buildkit-$buildkit_version.linux-$buildkit_arch.tar.gz
rootlesskit_name=rootlesskit-$rootlesskit_arch.tar.gz
buildkit=$(get BOCKER_BUILDKIT_ARCHIVE_PATH "https://github.com/moby/buildkit/releases/download/$buildkit_version/$buildkit_name" "$buildkit_name")
buildkit_license_file=$(get BOCKER_BUILDKIT_LICENSE_PATH "https://raw.githubusercontent.com/moby/buildkit/$buildkit_version/LICENSE" "buildkit-$buildkit_version.LICENSE")
rootlesskit=$(get BOCKER_ROOTLESSKIT_ARCHIVE_PATH "https://github.com/rootless-containers/rootlesskit/releases/download/$rootlesskit_version/$rootlesskit_name" "rootlesskit-$rootlesskit_version-$rootlesskit_name")
buildkit_source_file=$(get BOCKER_BUILDKIT_SOURCE_PATH "https://codeload.github.com/moby/buildkit/tar.gz/refs/tags/$buildkit_version" "buildkit-$buildkit_version-source.tar.gz")
rootlesskit_license_file=$(get BOCKER_ROOTLESSKIT_LICENSE_PATH "https://raw.githubusercontent.com/rootless-containers/rootlesskit/$rootlesskit_version/LICENSE" "rootlesskit-$rootlesskit_version.LICENSE")

check "$buildkit" "$buildkit_sum" "$buildkit_name"
check "$buildkit_license_file" "$buildkit_license" "BuildKit LICENSE"
check "$rootlesskit" "$rootlesskit_sum" "$rootlesskit_name"
check "$rootlesskit_license_file" "$rootlesskit_license" "RootlessKit LICENSE"
check "$buildkit_source_file" "$buildkit_source" "BuildKit source"

out=$root/native/buildkit-linux-$arch
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tar -xzf "$buildkit" -C "$work" bin/buildkitd bin/buildctl
tar -xzf "$rootlesskit" -C "$work" rootlesskit
rm -rf "$out"
mkdir -p "$out"
install -m 755 "$work/bin/buildkitd" "$work/bin/buildctl" "$work/rootlesskit" "$out/"
install -m 644 "$buildkit_license_file" "$out/buildkit-LICENSE"
install -m 644 "$rootlesskit_license_file" "$out/rootlesskit-LICENSE"
# The licences of the Go modules in each binary. BuildKit builds from vendored
# modules, so its binaries record no module sums; their licences come from
# vendor/ in its source archive. RootlessKit's come from the Go module proxy.
licenses=${BOCKER_LICENSES_PY_PATH:-$here/licenses.py}
for binary in buildkitd buildctl; do
    python3 -I "$licenses" go "$out/$binary" "$out/licenses/$binary" --vendor "$buildkit_source_file" --source "https://github.com/moby/buildkit/tree/$buildkit_version"
done
python3 -I "$licenses" go "$out/rootlesskit" "$out/licenses/rootlesskit" --source "https://github.com/rootless-containers/rootlesskit/tree/$rootlesskit_version"
echo "Fetched BuildKit $buildkit_version and RootlessKit $rootlesskit_version into $out"
