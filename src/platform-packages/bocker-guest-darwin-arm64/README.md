# @sugatoray-ai/bocker-guest-darwin-arm64

The guest image of the Bocker VM for [`@sugatoray-ai/bocker`](https://www.npmjs.com/package/@sugatoray-ai/bocker) on darwin-arm64: `Image` and `initramfs.gz`, which vfkit boots, and the image's `manifest.json`. Without it, Bocker downloads these files from GitHub Releases the first time the VM starts. Install it where `github.com` is blocked, so the whole install comes from your npm registry or its mirror:

```sh
npm install --global @sugatoray-ai/bocker @sugatoray-ai/bocker-guest-darwin-arm64
export BOCKER_GUEST_IMAGE_SOURCE_TYPE=npm
bocker machine start
```

Install the same version as `@sugatoray-ai/bocker`. With `BOCKER_GUEST_IMAGE_SOURCE_TYPE=npm`, Bocker copies the files from this package into its machine folder and checks each one against the SHA-256 its build pins, without contacting GitHub. The image holds Alpine Linux packages under the GPL and other licences: see [`THIRD_PARTY.md`](THIRD_PARTY.md).
