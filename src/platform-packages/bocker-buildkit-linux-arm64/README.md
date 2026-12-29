![@bocker/buildkit-linux-arm64](https://raw.githubusercontent.com/sugatoray/bocker/master/src/packages/bocker/docs/banner/platform-packages/bocker-buildkit-linux-arm64_2x.png)

# @bocker/buildkit-linux-arm64

This package supplies the unmodified `buildkitd` and `rootlesskit` binaries for Linux ARM64. npm selects it automatically when you install [`@bocker/buildkit`](https://www.npmjs.com/package/@bocker/buildkit).

## Start BuildKit

Use a Linux host with cgroup v2 and subordinate user and group IDs. With Bocker installed, run the following as a regular user.

```sh
npm install --global @bocker/buildkit
bocker system service &
bocker buildkit start
bocker buildkit info
```

Run `bocker buildkit stop` when finished. The platform package lists the bundled versions in the `bocker` field of its manifest and includes licence details in `THIRD_PARTY.md`.

[Configure Docker and Buildx](https://github.com/sugatoray/bocker/blob/master/src/packages/bocker/README.md#rootless-buildkit-for-docker-build)

## Contributing and support

Report bugs and gaps, and ask questions, in [GitHub Discussions](https://github.com/sugatoray/bocker/discussions). Only collaborators can open issues and pull requests. Read the [contributing guide](https://github.com/sugatoray/bocker/blob/master/CONTRIBUTING.md) first.
