#!/bin/sh
# Build the Bocker guest image for one architecture: the small Linux system
# that Bocker runs in a VM on macOS and Windows. It holds Alpine's kernel and
# packages, pinned in guest/alpine-<arch>.lock, plus native/linux-<arch>/
# from scripts/build-linux.sh. Writes dist/guest/linux-<arch>/ (or
# $BOCKER_GUEST_OUT/linux-<arch>/): the kernel, initramfs.gz, rootfs.tar.gz,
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
x64) alpine_arch=x86_64 kernel_name=vmlinuz buildkit_arch=amd64 ;;
arm64) alpine_arch=aarch64 kernel_name=Image buildkit_arch=arm64 ;;
*) usage ;;
esac
arch=$1
alpine=3.22
mirror=https://dl-cdn.alpinelinux.org/alpine/v$alpine
# BuildKit's release, for docker build in the guest: buildkitd runs rootless
# with Bocker's youki as its OCI runtime. BOCKER_BUILDKIT_ARCHIVE may name a
# local copy of the archive, and BOCKER_BUILDKIT_LICENSE of its LICENSE file,
# which the release archive doesn't include.
buildkit_version=v0.35.2
buildkit_license=c71d239df91726fc519c6eb72d318ec65820627232b2f796219e87dcf35d0ab4
buildkit_amd64=4c4f173e211d644cc02b04f6af5701d570888edcc28509e2b2835fa1cff49b67
buildkit_arm64=57def7822b3159b49843bcce41adde80f5622d0f28352acd5779a082b6ab9eb1

cd "$(dirname "$0")/.."
scripts=$PWD/scripts
guest=$PWD/guest
project=${BOCKER_PACKAGE_ROOT:-$PWD}
native=$project/native/linux-$arch
for file in bocker youki; do
    if [ ! -x "$native/$file" ]; then
        echo "native/linux-$arch/$file is missing. Run scripts/build-linux.sh $arch first." >&2
        exit 1
    fi
done
version=$(node -p "require('$project/package.json').version")
out=${BOCKER_GUEST_OUT:-$project/dist/guest}/linux-$arch
lock=$guest/alpine-$alpine_arch.lock

# apk.static runs on the build machine and installs packages for the target
# architecture without running their scripts.
case "$(uname -m)" in
x86_64)
    host_arch=x86_64
    apk_tools=f2d3e4815cb92e3be16e0fed045e183f02536eb3cfef0c54cab37b077117f559
    apk_keys=1069fa68769607690e46b0d689f1ad9b5e346be2752ece313685b4f29ec70e25
    ;;
aarch64 | arm64)
    host_arch=aarch64
    apk_tools=651f2424b6f9cc57481780608936b2f91b1847ae41f4142ac5fd530c9eb4badf
    apk_keys=2e4c85ae16cabeb53b4145006f883bf8e57d454bd3faff14d35ec7d8a0d05b1a
    ;;
*)
    echo "Build the guest image on an x86-64 or arm64 Linux machine." >&2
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
fetch apk-tools-static-2.14.14-r0.apk "$apk_tools"
fetch alpine-keys-2.5-r0.apk "$apk_keys"

root=$work/root
mkdir -p "$root"
cache=${BOCKER_GUEST_CACHE:-${XDG_CACHE_HOME:-$HOME/.cache}/bocker-guest}/$alpine_arch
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
install -m 755 "$guest/selftest" "$guest/agent" "$root/usr/local/lib/bocker-guest/"
install -m 755 "$native/bocker" "$native/youki" "$root/usr/local/bin/"
buildkit_archive=$cache/buildkit-$buildkit_version.linux-$buildkit_arch.tar.gz
if [ -n "${BOCKER_BUILDKIT_ARCHIVE:-}" ]; then
    cp "$BOCKER_BUILDKIT_ARCHIVE" "$buildkit_archive"
elif [ ! -f "$buildkit_archive" ]; then
    curl -fsSL "https://github.com/moby/buildkit/releases/download/$buildkit_version/buildkit-$buildkit_version.linux-$buildkit_arch.tar.gz" -o "$buildkit_archive.part"
    mv "$buildkit_archive.part" "$buildkit_archive"
fi
eval "buildkit_sum=\$buildkit_$buildkit_arch"
printf '%s  %s\n' "$buildkit_sum" "$buildkit_archive" | sha256sum -c --quiet
mkdir -p "$work/buildkit"
tar -xzf "$buildkit_archive" -C "$work/buildkit" bin/buildkitd bin/buildctl
install -m 755 "$work/buildkit/bin/buildkitd" "$work/buildkit/bin/buildctl" "$root/usr/local/bin/"
buildkit_license_file=$cache/buildkit-$buildkit_version.LICENSE
if [ -n "${BOCKER_BUILDKIT_LICENSE:-}" ]; then
    cp "$BOCKER_BUILDKIT_LICENSE" "$buildkit_license_file"
elif [ ! -f "$buildkit_license_file" ]; then
    curl -fsSL "https://raw.githubusercontent.com/moby/buildkit/$buildkit_version/LICENSE" -o "$buildkit_license_file.part"
    mv "$buildkit_license_file.part" "$buildkit_license_file"
fi
printf '%s  %s\n' "$buildkit_license" "$buildkit_license_file" | sha256sum -c --quiet
install -d "$root/usr/share/licenses/youki" "$root/usr/share/licenses/buildkit"
install -m 644 "$native/youki-LICENSE" "$root/usr/share/licenses/youki/LICENSE"
install -m 644 "$buildkit_license_file" "$root/usr/share/licenses/buildkit/LICENSE"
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
echo "Built the linux-$arch guest image in $out"
