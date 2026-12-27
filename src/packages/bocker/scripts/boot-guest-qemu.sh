#!/bin/sh
# Boot a guest image from scripts/build-guest.sh under QEMU, with the serial
# console on stdout. For checking the image on Linux: Bocker itself uses
# Virtualization.framework on macOS and WSL2 on Windows. Uses KVM when
# /dev/kvm is usable and emulation otherwise. Extra arguments go on the
# kernel command line, for example bocker.selftest=1.
set -eu

if [ $# -lt 3 ]; then
    echo "usage: scripts/boot-guest-qemu.sh x64|arm64 IMAGE_DIR DATA_DISK [KERNEL_ARGS...]" >&2
    exit 2
fi
arch=$1 image=$2 disk=$3
shift 3

accel=tcg
[ -w /dev/kvm ] && [ "$arch" = "$(uname -m | sed 's/x86_64/x64/;s/aarch64/arm64/')" ] && accel=kvm
case "$arch" in
x64)
    set -- qemu-system-x86_64 -machine q35 -cpu max -kernel "$image/vmlinuz" \
        -append "console=ttyS0 quiet panic=-1 $*"
    ;;
arm64)
    set -- qemu-system-aarch64 -machine virt -cpu max -kernel "$image/Image" \
        -append "console=ttyAMA0 quiet panic=-1 $*"
    ;;
*)
    echo "usage: scripts/boot-guest-qemu.sh x64|arm64 IMAGE_DIR DATA_DISK [KERNEL_ARGS...]" >&2
    exit 2
    ;;
esac
exec "$@" -accel "$accel" -smp 2 -m 1536 -nographic -no-reboot \
    -initrd "$image/initramfs.gz" \
    -drive "file=$disk,if=virtio,format=raw" \
    -nic user,model=virtio-net-pci
