#!/bin/sh
# Fetch the pinned vfkit release into native/<platform>/, beside bocker, where
# Bocker looks for it. Each download is checked against scripts/vfkit.pins.
#
# Local copies instead of downloads: BOCKER_VFKIT_BINARY_PATH, BOCKER_VFKIT_LICENSE_PATH.
# BOCKER_VFKIT_PINS_PATH, BOCKER_LICENSES_PY_PATH and BOCKER_PACKAGE_ROOT_PATH are for tests.
set -eu

case "${1:-}" in
darwin-arm64 | darwin-x64) ;;
*) echo "usage: scripts/fetch-vfkit.sh darwin-arm64|darwin-x64" >&2; exit 2 ;;
esac
key=$1

here=$(cd "$(dirname "$0")" && pwd)
root=${BOCKER_PACKAGE_ROOT_PATH:-$(dirname "$here")}
pins=${BOCKER_VFKIT_PINS_PATH:-$here/vfkit.pins}
. "$pins"
cache=${BOCKER_VFKIT_CACHE_PATH:-${XDG_CACHE_HOME:-$HOME/.cache}/bocker-vfkit}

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

# check FILE DIGEST LABEL (macOS has shasum; Linux has sha256sum)
check() {
    # Hash stdin so backslashes in Windows paths don't escape the digest.
    if command -v sha256sum >/dev/null; then
        actual=$(sha256sum < "$1" | cut -d ' ' -f 1)
    else
        actual=$(shasum -a 256 < "$1" | cut -d ' ' -f 1)
    fi
    if [ "$actual" != "$2" ]; then
        echo "$3 does not match its pinned SHA-256 $2 (got $actual): $1" >&2
        exit 1
    fi
}

binary=$(get BOCKER_VFKIT_BINARY_PATH "https://github.com/crc-org/vfkit/releases/download/$vfkit_version/vfkit" "vfkit-$vfkit_version")
license=$(get BOCKER_VFKIT_LICENSE_PATH "https://raw.githubusercontent.com/crc-org/vfkit/$vfkit_version/LICENSE" "vfkit-$vfkit_version.LICENSE")
check "$binary" "$vfkit" "vfkit $vfkit_version"
check "$license" "$vfkit_license" "vfkit LICENSE"

out=$root/native/$key
mkdir -p "$out"
install -m 755 "$binary" "$out/vfkit"
install -m 644 "$license" "$out/vfkit-LICENSE"
# The licences of the Go modules in vfkit, from the Go module proxy.
python3 -I "${BOCKER_LICENSES_PY_PATH:-$here/licenses.py}" go "$out/vfkit" "$out/licenses/vfkit" --source "https://github.com/crc-org/vfkit/tree/$vfkit_version"
echo "Fetched vfkit $vfkit_version into $out"
