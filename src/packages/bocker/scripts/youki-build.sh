#!/bin/sh
# Keep a built youki in one file, so that another build of the same release
# can use it instead of compiling youki again:
#   scripts/youki-build.sh pack x64|arm64 FILE        from native/linux-<arch>/
#   scripts/youki-build.sh unpack x64|arm64 FILE DIR  into DIR
# The file also holds the checksums of what youki is built from: the build
# script (with youki's version and digest), its patches and licenses.py.
# Unpacking fails if they differ here, so a youki without a new patch is never
# used. scripts/build-linux.sh unpacks the file that BOCKER_YOUKI_BUILD_PATH names.
set -eu

usage() {
    echo "usage: scripts/youki-build.sh pack x64|arm64 FILE | unpack x64|arm64 FILE DIR" >&2
    exit 2
}

case "${1:-} ${2:-} $#" in
"pack x64 3" | "pack arm64 3" | "unpack x64 4" | "unpack arm64 4") ;;
*) usage ;;
esac
action=$1 arch=$2 file=$3
project=$(cd "$(dirname "$0")/.." && pwd)
staging=$(mktemp -d)
trap 'rm -rf "$staging"' EXIT

(
    cd "$project"
    echo "linux-$arch"
    sha256sum scripts/build-linux.sh scripts/licenses.py scripts/youki-*.patch
) > "$staging/inputs"

if [ "$action" = pack ]; then
    native=$project/native/linux-$arch
    for part in youki youki-LICENSE licenses/youki; do
        if [ ! -e "$native/$part" ]; then
            echo "native/linux-$arch/$part is missing. Run scripts/build-linux.sh $arch first." >&2
            exit 1
        fi
    done
    mkdir -p "$(dirname "$file")"
    mv "$staging/inputs" "$staging/youki-inputs"
    tar -cf "$file" -C "$staging" youki-inputs -C "$native" youki youki-LICENSE licenses/youki
    exit
fi

mkdir "$staging/build"
tar -xf "$file" -C "$staging/build"
if ! changes=$(diff "$staging/build/youki-inputs" "$staging/inputs"); then
    echo "$file holds a youki that was built from other files than those here (< there, > here):" >&2
    echo "$changes" >&2
    echo "Build youki again. For an npm publish, run Bocker VM image release again." >&2
    exit 1
fi
mkdir -p "$4"
cp -R "$staging/build/." "$4"
