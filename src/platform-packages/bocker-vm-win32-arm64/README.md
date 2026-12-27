# @bocker/vm-win32-arm64

The Bocker VM image for [`@sugatoray-ai/bocker`](https://www.npmjs.com/package/@sugatoray-ai/bocker) on win32-arm64: `rootfs.tar.gz`, which WSL2 imports, and the image's `manifest.json`. It pairs with the `@bocker/win32-arm64` client. Bocker downloads the image from GitHub Releases by default. To use your npm registry or mirror on Windows on Arm64, install both packages and select npm mode in your shell.

```powershell
npm install --global @sugatoray-ai/bocker @bocker/vm-win32-arm64
$env:BOCKER_VM_IMAGE_SOURCE_TYPE = "npm"
bocker machine fetch
bocker machine start
```

Install the same version as `@sugatoray-ai/bocker`. With `BOCKER_VM_IMAGE_SOURCE_TYPE=npm`, Bocker copies the files from this package into its machine folder and checks each one against the SHA-256 its build pins, without contacting GitHub. The image holds Alpine Linux packages under the GPL and other licences: see [`THIRD_PARTY.md`](THIRD_PARTY.md).
