![@bocker/linux-arm64](https://raw.githubusercontent.com/sugatoray/bocker/master/src/packages/bocker/docs/banner/platform-packages/bocker-linux-arm64_2x.png)

# @bocker/linux-arm64

Linux ARM64 users get this package automatically when they install [`@sugatoray-ai/bocker`](https://www.npmjs.com/package/@sugatoray-ai/bocker). It contains the native `bocker` and `youki` binaries for linux-arm64.

## Install and verify

Use a regular account on a cgroup v2 host with unprivileged user namespaces. Bocker runs containers directly on Linux.

```sh
npm install --global @sugatoray-ai/bocker
bocker --version
```

Keep optional dependencies enabled so npm installs both binaries. For Docker builds, add [`@bocker/buildkit`](https://www.npmjs.com/package/@bocker/buildkit).

[Run your first container](https://github.com/sugatoray/bocker/blob/master/src/packages/bocker/README.md#run-your-first-container)

## Contributing and support

Report bugs and gaps, and ask questions, in [GitHub Discussions](https://github.com/sugatoray/bocker/discussions). Only collaborators can open issues and pull requests. Read the [contributing guide](https://github.com/sugatoray/bocker/blob/master/CONTRIBUTING.md) first.
