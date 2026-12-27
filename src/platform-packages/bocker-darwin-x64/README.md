![@bocker/darwin-x64](https://raw.githubusercontent.com/sugatoray/bocker/master/src/packages/bocker/docs/banner/platform-packages/bocker-darwin-x64_2x.png)

# @bocker/darwin-x64

Intel Mac users get this package automatically when they install [`@sugatoray-ai/bocker`](https://www.npmjs.com/package/@sugatoray-ai/bocker). It contains the native `bocker` and `vfkit` binaries for darwin-x64.

## Install and verify

The client uses vfkit and Apple’s Virtualization framework to run Linux containers in the Bocker VM.

```sh
npm install --global @sugatoray-ai/bocker
bocker --version
```

The first container command downloads the VM image from GitHub Releases. If GitHub is blocked, install [`@bocker/vm-darwin-x64`](https://www.npmjs.com/package/@bocker/vm-darwin-x64) at the same version and set `BOCKER_VM_IMAGE_SOURCE_TYPE=npm` before starting Bocker.

[Set up the VM behind a firewall](https://github.com/sugatoray/bocker/blob/master/src/packages/bocker/README.md#behind-a-firewall)
