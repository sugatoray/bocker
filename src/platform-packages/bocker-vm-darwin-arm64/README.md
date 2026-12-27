# @bocker/vm-darwin-arm64

The Bocker VM image for [`@sugatoray-ai/bocker`](https://www.npmjs.com/package/@sugatoray-ai/bocker) on darwin-arm64: `Image` and `initramfs.gz`, which vfkit boots, and the image's `manifest.json`. It pairs with the `@bocker/darwin-arm64` client. Bocker downloads the image from GitHub Releases by default. To use your npm registry or mirror on macOS on Apple silicon, install both packages and select npm mode in your shell.

```sh
npm install --global @sugatoray-ai/bocker @bocker/vm-darwin-arm64
export BOCKER_VM_IMAGE_SOURCE_TYPE=npm
bocker machine fetch
bocker machine start
```

Install the same version as `@sugatoray-ai/bocker`. With `BOCKER_VM_IMAGE_SOURCE_TYPE=npm`, Bocker copies the files from this package into its machine folder and checks each one against the SHA-256 its build pins, without contacting GitHub. The image holds Alpine Linux packages under the GPL and other licences: see [`THIRD_PARTY.md`](THIRD_PARTY.md).
