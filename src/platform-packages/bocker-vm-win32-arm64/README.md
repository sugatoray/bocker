![@bocker/vm-win32-arm64](https://raw.githubusercontent.com/sugatoray/bocker/master/src/packages/bocker/docs/banner/platform-packages/bocker-vm-win32-arm64_2x.png)

# @bocker/vm-win32-arm64

Use this Linux VM image on Windows ARM64 when GitHub Releases is blocked. [`@sugatoray-ai/bocker`](https://www.npmjs.com/package/@sugatoray-ai/bocker) installs the `@bocker/win32-arm64` client automatically. Install the matching image separately and keep all three packages at the same version.

## Start the VM from npm

Enable WSL2 first. Run these commands in PowerShell.

```powershell
npm install --global @sugatoray-ai/bocker @bocker/vm-win32-arm64
bocker ps
bocker machine status
```

Bocker automatically selects this installed image. Set `BOCKER_VM_IMAGE_SOURCE_TYPE=npm` to require local files or use `download` to select the release server. Run `bocker machine fetch --force` to refresh cached files. Bocker checks the manifest against the SHA-256 pinned in the client and verifies each image file before use.

## Image contents

The package contains `rootfs.tar.gz`, which WSL2 imports, and the image's `manifest.json`. See `THIRD_PARTY.md` in the installed package for Alpine Linux components and their licences.

[VM setup and troubleshooting](https://github.com/sugatoray/bocker/blob/master/src/packages/bocker/README.md#behind-a-firewall)

## Contributing and support

Report bugs and gaps, and ask questions, in [GitHub Discussions](https://github.com/sugatoray/bocker/discussions). Only collaborators can open issues and pull requests. Read the [contributing guide](https://github.com/sugatoray/bocker/blob/master/CONTRIBUTING.md) first.
