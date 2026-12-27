![@bocker/vm-darwin-arm64](https://raw.githubusercontent.com/sugatoray/bocker/master/src/packages/bocker/docs/banner/platform-packages/bocker-vm-darwin-arm64_2x.png)

# @bocker/vm-darwin-arm64

Use this Linux VM image on Apple silicon Macs when GitHub Releases is blocked. [`@sugatoray-ai/bocker`](https://www.npmjs.com/package/@sugatoray-ai/bocker) installs the `@bocker/darwin-arm64` client automatically. Install the matching image separately and keep all three packages at the same version.

## Start the VM from npm

Run these commands in a shell on a Mac with virtualization support.

```sh
npm install --global @sugatoray-ai/bocker @bocker/vm-darwin-arm64
export BOCKER_VM_IMAGE_SOURCE_TYPE=npm
bocker machine fetch
bocker machine start
bocker machine status
```

Set `BOCKER_VM_IMAGE_SOURCE_TYPE=npm` in each new shell or save it in your shell profile. Bocker checks the manifest against the SHA-256 pinned in the client and verifies each image file before use.

## Image contents

The package contains `Image` and `initramfs.gz`, which vfkit boots, and the image's `manifest.json`. See `THIRD_PARTY.md` in the installed package for Alpine Linux components and their licences.

[VM setup and troubleshooting](https://github.com/sugatoray/bocker/blob/master/src/packages/bocker/README.md#behind-a-firewall)
