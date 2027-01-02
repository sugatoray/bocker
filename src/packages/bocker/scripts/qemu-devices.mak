# The devices that scripts/build-qemu-windows.sh builds into QEMU, with
# --without-default-devices: the q35 machine that scripts/boot-guest-qemu.sh
# boots the Bocker VM on, and the virtio devices the VM uses. Kconfig adds
# what these select (PCIe root, ICH9, the serial port, fw_cfg).
CONFIG_Q35=y
CONFIG_VIRTIO_PCI=y
# -drive if=virtio: the data disk.
CONFIG_VIRTIO_BLK=y
# -nic user,model=virtio-net-pci.
CONFIG_VIRTIO_NET=y
# A virtio-serial port on a named pipe or loopback socket is the bridge
# transport QEMU can offer on Windows, where it has no vsock.
CONFIG_VIRTIO_SERIAL=y
CONFIG_VIRTIO_RNG=y
CONFIG_VIRTIO_BALLOON=y
