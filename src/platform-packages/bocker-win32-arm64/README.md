![@bocker/win32-arm64](https://raw.githubusercontent.com/sugatoray/bocker/master/src/packages/bocker/docs/banner/platform-packages/bocker-win32-arm64_2x.png)

# @bocker/win32-arm64

Windows ARM64 users get this package automatically when they install [`@sugatoray-ai/bocker`](https://www.npmjs.com/package/@sugatoray-ai/bocker). It contains the native `bocker.exe` binary for win32-arm64.

## Install and verify

Enable WSL2 and run the following in PowerShell. The client runs Linux containers in the Bocker WSL2 distribution.

```powershell
npm install --global @sugatoray-ai/bocker
bocker --version
```

The first container command starts the VM. To avoid downloading its image from GitHub Releases, install [`@bocker/vm-win32-arm64`](https://www.npmjs.com/package/@bocker/vm-win32-arm64) at the same version. Bocker selects it automatically.

[Set up the VM behind a firewall](https://github.com/sugatoray/bocker/blob/master/src/packages/bocker/README.md#behind-a-firewall)

## Contributing and support

Report bugs and gaps, and ask questions, in [GitHub Discussions](https://github.com/sugatoray/bocker/discussions). Only collaborators can open issues and pull requests. Read the [contributing guide](https://github.com/sugatoray/bocker/blob/master/CONTRIBUTING.md) first.
