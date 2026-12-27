![@bocker/win32-arm64](https://raw.githubusercontent.com/sugatoray/bocker/master/src/packages/bocker/docs/banner/platform-packages/bocker-win32-arm64_2x.png)

# @bocker/win32-arm64

Windows ARM64 users get this package automatically when they install [`@sugatoray-ai/bocker`](https://www.npmjs.com/package/@sugatoray-ai/bocker). It contains the native `bocker.exe` binary for win32-arm64.

## Install and verify

Enable WSL2 and run the following in PowerShell. The client runs Linux containers in the Bocker WSL2 distribution.

```powershell
npm install --global @sugatoray-ai/bocker
bocker --version
```

The first container command downloads the VM image from GitHub Releases. If GitHub is blocked, install [`@bocker/vm-win32-arm64`](https://www.npmjs.com/package/@bocker/vm-win32-arm64) at the same version and set `BOCKER_VM_IMAGE_SOURCE_TYPE=npm` before starting Bocker.

[Set up the VM behind a firewall](https://github.com/sugatoray/bocker/blob/master/src/packages/bocker/README.md#behind-a-firewall)
