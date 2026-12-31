#!/bin/sh
# Build the Bocker VM image for one architecture: the small Linux system
# that Bocker runs in a VM on macOS and Windows. It holds Alpine's kernel and
# packages, pinned in guest/alpine-<arch>.lock, plus native/linux-<arch>/
# from scripts/build-linux.sh and native/buildkit-linux-<arch>/ (rootless
# BuildKit, with youki as its worker) from scripts/fetch-buildkit.sh. Writes dist/guest/linux-<arch>/ (or
# $BOCKER_VM_IMAGE_OUT_PATH/linux-<arch>/): the kernel, initramfs.gz, rootfs.tar.gz,
# manifest.json and SHA256SUMS. --update-lock resolves guest/packages afresh
# and rewrites the lock file instead of installing the pinned versions.
set -eu

usage() {
    echo "usage: scripts/build-guest.sh [--update-lock] x64|arm64" >&2
    exit 2
}

update_lock=
if [ "${1:-}" = --update-lock ]; then
    update_lock=1
    shift
fi
case "${1:-}" in
x64) alpine_arch=x86_64 kernel_name=vmlinuz ;;
arm64) alpine_arch=aarch64 kernel_name=Image ;;
*) usage ;;
esac
arch=$1
alpine=3.22
mirror=https://dl-cdn.alpinelinux.org/alpine/v$alpine

cd "$(dirname "$0")/.."
scripts=$PWD/scripts
guest=$PWD/guest
project=${BOCKER_PACKAGE_ROOT_PATH:-$PWD}
native=$project/native/linux-$arch
for file in bocker youki; do
    if [ ! -x "$native/$file" ]; then
        echo "native/linux-$arch/$file is missing. Run scripts/build-linux.sh $arch first." >&2
        exit 1
    fi
done
buildkit=$project/native/buildkit-linux-$arch
for file in buildkitd buildctl rootlesskit buildkit-LICENSE rootlesskit-LICENSE; do
    if [ ! -f "$buildkit/$file" ]; then
        echo "native/buildkit-linux-$arch/$file is missing. Run scripts/fetch-buildkit.sh $arch first." >&2
        exit 1
    fi
done
for dir in bocker youki; do
    if [ ! -d "$native/licenses/$dir" ]; then
        echo "native/linux-$arch/licenses/$dir is missing. Run scripts/build-linux.sh $arch first." >&2
        exit 1
    fi
done
for dir in buildkitd buildctl rootlesskit; do
    if [ ! -d "$buildkit/licenses/$dir" ]; then
        echo "native/buildkit-linux-$arch/licenses/$dir is missing. Run scripts/fetch-buildkit.sh $arch first." >&2
        exit 1
    fi
done
version=$(node -p "require('$project/package.json').version")
out=${BOCKER_VM_IMAGE_OUT_PATH:-$project/dist/guest}/linux-$arch
lock=$guest/alpine-$alpine_arch.lock

# apk.static runs on the build machine and installs packages for the target
# architecture without running their scripts.
case "$(uname -m)" in
x86_64)
    host_arch=x86_64
    apk_tools=1e3f3ef9b817b148990ebd266c3560b200741773b91cc6bfdb484bd929dce854
    apk_keys=1069fa68769607690e46b0d689f1ad9b5e346be2752ece313685b4f29ec70e25
    ;;
aarch64 | arm64)
    host_arch=aarch64
    apk_tools=6f3a5e41df67d94142c57cdad0fbe9077517a8992f3e5e23d55d5482cda63bc9
    apk_keys=2e4c85ae16cabeb53b4145006f883bf8e57d454bd3faff14d35ec7d8a0d05b1a
    ;;
*)
    echo "Build the VM image on an x86-64 or arm64 Linux machine." >&2
    exit 1
    ;;
esac

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
fetch() {
    curl -fsSL "$mirror/main/$host_arch/$1" -o "$work/$1"
    printf '%s  %s\n' "$2" "$work/$1" | sha256sum -c --quiet
    mkdir -p "$work/tools"
    tar -xzf "$work/$1" -C "$work/tools" 2>/dev/null
}
fetch apk-tools-static-2.14.15-r0.apk "$apk_tools"
fetch alpine-keys-2.5-r0.apk "$apk_keys"

root=$work/root
mkdir -p "$root"
cache=${BOCKER_VM_IMAGE_CACHE_PATH:-${XDG_CACHE_HOME:-$HOME/.cache}/bocker-guest}/$alpine_arch
mkdir -p "$cache"
apk() {
    "$work/tools/sbin/apk.static" --root "$root" --arch "$alpine_arch" \
        --keys-dir "$work/tools/usr/share/apk/keys/$alpine_arch" \
        --repository "$mirror/main" --repository "$mirror/community" \
        --cache-dir "$cache" --no-scripts --quiet "$@"
}
if [ -n "$update_lock" ]; then
    # shellcheck disable=SC2046
    apk add --initdb $(cat "$guest/packages")
    awk -F: '$1 == "P" { name = $2 } $1 == "V" { print name "=" $2 }' "$root/lib/apk/db/installed" | sort > "$lock"
    echo "Wrote $lock"
else
    # shellcheck disable=SC2046
    apk add --initdb $(cat "$lock")
fi

# Package scripts didn't run, so make busybox's links here.
while read -r applet; do
    [ -e "$root/$applet" ] || [ -L "$root/$applet" ] || ln -s /bin/busybox "$root/$applet"
done < "$root/etc/busybox-paths.d/busybox"

install -m 755 "$guest/init" "$root/init"
install -m 644 "$guest/inittab" "$root/etc/inittab"
install -d "$root/etc/bocker-guest" "$root/usr/local/lib/bocker-guest" "$root/home/bocker" "$root/var/lib/bocker"
install -m 644 "$guest/modules" "$root/etc/bocker-guest/modules"
install -m 755 "$guest/selftest" "$guest/agent" "$guest/engine" "$guest/buildkit" "$guest/power" "$guest/shutdown" "$guest/wsl-setup" "$guest/wsl-agent" "$guest/wsl-relay" "$root/usr/local/lib/bocker-guest/"
# WSL reads this when the root filesystem is imported as a distribution.
install -m 644 "$guest/wsl.conf" "$root/etc/wsl.conf"
install -m 755 "$native/bocker" "$native/youki" "$root/usr/local/bin/"
install -m 755 "$buildkit/buildkitd" "$buildkit/buildctl" "$buildkit/rootlesskit" "$root/usr/local/bin/"
install -d "$root/usr/share/licenses/youki" "$root/usr/share/licenses/buildkit" "$root/usr/share/licenses/rootlesskit"
install -m 644 "$native/youki-LICENSE" "$root/usr/share/licenses/youki/LICENSE"
install -m 644 "$buildkit/buildkit-LICENSE" "$root/usr/share/licenses/buildkit/LICENSE"
install -m 644 "$buildkit/rootlesskit-LICENSE" "$root/usr/share/licenses/rootlesskit/LICENSE"
# The licence texts of everything compiled into those binaries.
install -d "$root/usr/share/licenses/bocker-guest"
cp -R "$native/licenses/." "$buildkit/licenses/." "$root/usr/share/licenses/bocker-guest/"
echo "$version" > "$root/etc/bocker-guest/version"
echo bocker > "$root/etc/hostname"
echo 'bocker:x:1000:1000:Bocker:/home/bocker:/bin/sh' >> "$root/etc/passwd"
echo 'bocker:x:1000:' >> "$root/etc/group"
echo 'bocker:100000:65536' > "$root/etc/subuid"
echo 'bocker:100000:65536' > "$root/etc/subgid"

kernel_release=$(ls "$root/lib/modules")
rm -rf "$out"
mkdir -p "$out"
export SOURCE_DATE_EPOCH="${SOURCE_DATE_EPOCH:-$(git log -1 --format=%ct 2>/dev/null || echo 0)}"
python3 -I "$scripts/guest-archive.py" kernel "$root/boot/vmlinuz-virt" "$out/$kernel_name"
python3 -I "$scripts/guest-archive.py" rootfs "$root" "$out"
python3 -I "$scripts/guest-archive.py" manifest "$out" "$arch" "$version" "$kernel_release" "$alpine"
# For the VM image packages, beside the image rather than in its manifest.
mkdir "$out/licenses"
cp -R "$native/licenses/." "$buildkit/licenses/." "$out/licenses"
echo "Built the linux-$arch VM image in $out"
