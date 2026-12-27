![@bocker/darwin-arm64](https://raw.githubusercontent.com/sugatoray/bocker/master/src/packages/bocker/docs/banner/platform-packages/bocker-darwin-arm64_2x.png)

# @bocker/darwin-arm64

Apple silicon Mac users get this package automatically when they install [`@sugatoray-ai/bocker`](https://www.npmjs.com/package/@sugatoray-ai/bocker). It contains the native `bocker` and `vfkit` binaries for darwin-arm64.

## Install and verify

The client uses vfkit and Apple’s Virtualization framework to run Linux containers in the Bocker VM.

```sh
npm install --global @sugatoray-ai/bocker
bocker --version
```

The first container command downloads the VM image from GitHub Releases. If GitHub is blocked, install [`@bocker/vm-darwin-arm64`](https://www.npmjs.com/package/@bocker/vm-darwin-arm64) at the same version and set `BOCKER_VM_IMAGE_SOURCE_TYPE=npm` before starting Bocker.

[Set up the VM behind a firewall](https://github.com/sugatoray/bocker/blob/master/src/packages/bocker/README.md#behind-a-firewall)
