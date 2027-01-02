#!/bin/sh
# Cross-compile a trimmed QEMU for Windows into native/backend-qemu-win32-<arch>/:
# qemu-system-x86_64.exe with the Windows Hypervisor Platform accelerator
# (whpx) and QEMU's software CPU (tcg), user-mode networking, the devices in
# scripts/qemu-devices.mak, and only the firmware that a direct kernel boot of
# the Bocker VM reads. It is what @bocker/backend-qemu-win32-<arch> would carry for
# BOCKER_MACHINE_DRIVER=qemu (meta/notes/windows-backends/FEASIBILITY_STUDY.md).
# Every library is linked in statically, so the program needs only Windows' own
# DLLs. Each source is checked against scripts/qemu.pins, and QEMU's source is
# kept beside the binary, because QEMU is GPL-2.0.
#
# Runs on Debian or Ubuntu with MinGW-w64 (gcc-mingw-w64-x86-64,
# g++-mingw-w64-x86-64), meson 1.4 or newer (glib needs it; Ubuntu 24.04 has
# 1.3), ninja-build, pkg-config, python3, bzip2, curl and git, as the Bocker
# QEMU workflow installs them. Only x64 for now: arm64
# would need an aarch64 MinGW toolchain (llvm-mingw) and native/backend-qemu-win32-arm64/.
#
# BOCKER_QEMU_PINS_PATH, BOCKER_QEMU_CACHE_PATH, BOCKER_QEMU_WORK_PATH (kept
# after the build, for its logs) and BOCKER_PACKAGE_ROOT_PATH are for tests and
# local builds.
set -eu

case "${1:-}" in
x64) host=x86_64-w64-mingw32 ;;
*) echo "usage: scripts/build-qemu-windows.sh x64" >&2; exit 2 ;;
esac
arch=$1

here=$(cd "$(dirname "$0")" && pwd)
root=${BOCKER_PACKAGE_ROOT_PATH:-$(dirname "$here")}
pins=${BOCKER_QEMU_PINS_PATH:-$here/qemu.pins}
. "$pins"
cache=${BOCKER_QEMU_CACHE_PATH:-${XDG_CACHE_HOME:-$HOME/.cache}/bocker-qemu}
if [ -n "${BOCKER_QEMU_WORK_PATH:-}" ]; then
    work=$BOCKER_QEMU_WORK_PATH
else
    work=$(mktemp -d)
    trap 'rm -rf "${work:?}"' EXIT
fi
jobs=$(nproc 2>/dev/null || echo 2)
prefix=$work/prefix
mkdir -p "$cache" "$work/src" "$prefix/lib/pkgconfig"

# archive NAME FILE: the pinned archive NAME_url (or NAME_fallback), cached as
# FILE and checked against the SHA-256 in NAME; prints the cached path.
archive() {
    eval "sum=\$$1 url=\$${1}_url fallback=\${${1}_fallback:-}"
    file=$cache/$2
    for source in "$url" $fallback; do
        if [ -f "$file" ] && [ "$(sha256sum < "$file" | cut -d ' ' -f 1)" = "$sum" ]; then
            break
        fi
        rm -f "$file" "$file.part"
        if curl -fsSL "$source" -o "$file.part"; then mv "$file.part" "$file"; fi
    done
    actual=none
    [ -f "$file" ] && actual=$(sha256sum < "$file" | cut -d ' ' -f 1)
    if [ "$actual" != "$sum" ]; then
        echo "$2 does not match its pinned SHA-256 $sum (got $actual)" >&2
        exit 1
    fi
    echo "$file"
}

# checkout NAME DIR: the pinned commit NAME_commit, fetched from NAME_git (or
# NAME_git_fallback) into a bare copy in the cache, then written into DIR.
checkout() {
    eval "commit=\$${1}_commit url=\$${1}_git fallback=\${${1}_git_fallback:-}"
    mirror=$cache/$1.git
    [ -d "$mirror" ] || git init -q --bare "$mirror"
    for source in "$url" $fallback; do
        git --git-dir="$mirror" cat-file -e "$commit^{commit}" 2>/dev/null && break
        git --git-dir="$mirror" fetch -q --depth 1 "$source" "$commit" || true
    done
    if ! git --git-dir="$mirror" cat-file -e "$commit^{commit}" 2>/dev/null; then
        echo "$1: commit $commit is not at $url${fallback:+ or $fallback}" >&2
        exit 1
    fi
    rm -rf "${2:?}"
    mkdir -p "$2"
    git --git-dir="$mirror" archive "$commit" | tar -x -C "$2"
}

# unpack ARCHIVE NAME: into $work/src/NAME, without the archive's top folder.
unpack() {
    rm -rf "${work:?}/src/${2:?}"
    mkdir -p "$work/src/$2"
    tar -xf "$1" -C "$work/src/$2" --strip-components 1
}

# step NAME COMMAND...: run quietly, and show the end of its log if it fails.
step() {
    log=$work/$1.log
    shift
    if ! "$@" > "$log" 2>&1; then
        tail -60 "$log" >&2
        echo "Failed; the whole log is $log (set BOCKER_QEMU_WORK_PATH to keep it)." >&2
        exit 1
    fi
}

# Only this prefix's static libraries, never the build machine's. QEMU's
# configure otherwise looks for $host-pkg-config.
export PKG_CONFIG=pkg-config PKG_CONFIG_LIBDIR="$prefix/lib/pkgconfig" PKG_CONFIG_PATH=
# Function sections let --gc-sections drop what QEMU never calls from these
# libraries. QEMU itself is built without them: MinGW's GCC 13 then fails to
# assemble its SEH unwind data (".seh_endproc used in segment").
cflags="-O2 -ffunction-sections -fdata-sections"
cat > "$work/cross.ini" << INI
[binaries]
c = '$host-gcc'
cpp = '$host-g++'
ar = '$host-ar'
strip = '$host-strip'
windres = '$host-windres'
pkg-config = 'pkg-config'
[host_machine]
system = 'windows'
cpu_family = 'x86_64'
cpu = 'x86_64'
endian = 'little'
[built-in options]
c_args = ['-O2', '-ffunction-sections', '-fdata-sections', '-I$prefix/include']
cpp_args = ['-I$prefix/include']
c_link_args = ['-L$prefix/lib']
cpp_link_args = ['-L$prefix/lib']
INI

echo "Building zlib $zlib_version"
unpack "$(archive zlib "zlib-$zlib_version.tar.gz")" zlib
step zlib make -C "$work/src/zlib" -f win32/Makefile.gcc PREFIX="$host-" CFLAGS="$cflags" \
    SHARED_MODE=0 INCLUDE_PATH="$prefix/include" LIBRARY_PATH="$prefix/lib" BINARY_PATH="$prefix/bin" libz.a install
printf 'prefix=%s\nlibdir=${prefix}/lib\nincludedir=${prefix}/include\n\nName: zlib\nDescription: zlib compression library\nVersion: %s\nLibs: -L${libdir} -lz\nCflags: -I${includedir}\n' \
    "$prefix" "$zlib_version" > "$prefix/lib/pkgconfig/zlib.pc"

autotools() (
    cd "$work/src/$1"
    shift
    CFLAGS="$cflags" ./configure --host="$host" --prefix="$prefix" --enable-static --disable-shared "$@"
    make -j"$jobs"
    make install
)
echo "Building libffi $libffi_version"
unpack "$(archive libffi "libffi-$libffi_version.tar.gz")" libffi
step libffi autotools libffi --disable-docs --disable-multi-os-directory
echo "Building PCRE2 $pcre2_version"
unpack "$(archive pcre2 "pcre2-$pcre2_version.tar.bz2")" pcre2
step pcre2 autotools pcre2

echo "Building glib $glib_version"
checkout glib "$work/src/glib"
checkout gvdb "$work/src/glib/subprojects/gvdb"
checkout proxy_libintl "$work/src/glib/subprojects/proxy-libintl"
step glib-setup meson setup "$work/build-glib" "$work/src/glib" --cross-file "$work/cross.ini" \
    --prefix "$prefix" --libdir lib --buildtype release --default-library static --wrap-mode nodownload \
    -Dtests=false -Dintrospection=disabled -Dman-pages=disabled -Ddocumentation=false \
    -Dnls=disabled -Dsysprof=disabled -Dglib_debug=disabled -Dglib_assert=false -Dglib_checks=false
step glib ninja -C "$work/build-glib" install

# libslirp asks for iconv on Windows. win_iconv is one file over Windows'
# own conversion functions.
echo "Building win_iconv $win_iconv_version"
checkout win_iconv "$work/src/win-iconv"
step win-iconv sh -c "cd '$work/src/win-iconv' && $host-gcc $cflags -c win_iconv.c -o win_iconv.o &&
    $host-ar rcs '$prefix/lib/libiconv.a' win_iconv.o && cp iconv.h '$prefix/include/'"

echo "Building libslirp $libslirp_version"
unpack "$(archive libslirp "libslirp-$libslirp_version.tar.bz2")" libslirp
step slirp-setup meson setup "$work/build-slirp" "$work/src/libslirp" --cross-file "$work/cross.ini" \
    --prefix "$prefix" --libdir lib --buildtype release --default-library static
step slirp ninja -C "$work/build-slirp" install
# Its slirp.pc leaves out the define that a static link needs on Windows.
sed -i 's|^Cflags: .*|& -DLIBSLIRP_STATIC|' "$prefix/lib/pkgconfig/slirp.pc"

echo "Adding mingw-w64 $mingw_headers_version WHP headers"
checkout mingw_headers "$work/src/mingw-w64"
for header in winhvplatform.h winhvplatformdefs.h winhvemulation.h; do
    install -m 644 "$work/src/mingw-w64/mingw-w64-headers/include/$header" "$prefix/include/$header"
done

echo "Building QEMU $qemu_version"
checkout qemu "$work/src/qemu"
checkout keycodemapdb "$work/src/qemu/subprojects/keycodemapdb"
cp "$here/qemu-devices.mak" "$work/src/qemu/configs/devices/x86_64-softmmu/bocker.mak"
rm -rf "${work:?}/build-qemu"
mkdir -p "$work/build-qemu"
configure() (
    cd "$work/build-qemu"
    "$work/src/qemu/configure" --cross-prefix="$host-" --target-list=x86_64-softmmu --static \
        --disable-download --without-default-features --without-default-devices --with-devices-x86_64=bocker \
        --enable-tcg --enable-whpx --enable-slirp --disable-docs --disable-tools --disable-guest-agent \
        --disable-plugins --disable-debug-info --disable-werror \
        --extra-cflags="-O2 -I$prefix/include" --extra-ldflags="-Wl,--gc-sections -Wl,--no-insert-timestamp"
)
step qemu-setup configure
step qemu ninja -C "$work/build-qemu" qemu-system-x86_64.exe

out=$root/native/backend-qemu-win32-$arch
rm -rf "${out:?}"
mkdir -p "$out/share" "$out/licenses/qemu"
"$host-strip" -o "$out/qemu-system-x86_64.exe" "$work/build-qemu/qemu-system-x86_64.exe"
# A direct kernel boot (-kernel, -initrd) on q35 reads SeaBIOS and the option
# ROM that loads the kernel through fw_cfg DMA; with whpx, QEMU also loads the
# APIC option ROM, kvmvapic.bin. The driver passes romfile= to virtio-net-pci
# and -vga none, so no network boot ROM or VGA BIOS is read.
for firmware in bios-256k.bin linuxboot_dma.bin kvmvapic.bin; do
    install -m 644 "$work/src/qemu/pc-bios/$firmware" "$out/share/$firmware"
done
licenses=$out/licenses/qemu
install -m 644 "$work/src/qemu/COPYING" "$licenses/COPYING"
install -m 644 "$work/src/qemu/COPYING.LIB" "$licenses/COPYING.LIB"
install -m 644 "$work/src/glib/COPYING" "$licenses/glib-COPYING"
install -m 644 "$work/src/libslirp/COPYRIGHT" "$licenses/libslirp-COPYRIGHT"
install -m 644 "$work/src/pcre2/LICENCE.md" "$licenses/pcre2-LICENCE.md"
install -m 644 "$work/src/libffi/LICENSE" "$licenses/libffi-LICENSE"
install -m 644 "$work/src/zlib/LICENSE" "$licenses/zlib-LICENSE"
install -m 644 "$work/src/win-iconv/readme.txt" "$licenses/win_iconv-readme.txt"
# GPL-2.0 section 3: QEMU's corresponding source as built, beside the package
# rather than in it (40 MB), for the release to offer as it offers the VM's
# sources. The device list and pins that chose what was built go with the
# licences.
source=$root/native/qemu-source
rm -rf "${source:?}"
mkdir -p "$source"
tar -czf "$source/qemu-$qemu_version.tar.gz" -C "$work/src" --exclude=bocker.mak \
    --transform "s,^qemu,qemu-$qemu_version," qemu
install -m 644 "$here/qemu.pins" "$here/qemu-devices.mak" "$here/build-qemu-windows.sh" "$licenses/"
echo "Built QEMU $qemu_version for win32-$arch into $out"
