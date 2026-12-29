![@bocker/buildkit](https://raw.githubusercontent.com/sugatoray/bocker/master/src/packages/bocker/docs/banner/platform-packages/bocker-buildkit_2x.png)

# @bocker/buildkit

Use rootless BuildKit with [`@sugatoray-ai/bocker`](https://www.npmjs.com/package/@sugatoray-ai/bocker) for `docker build` and `docker compose build` on Linux. npm installs the matching binaries for [x64](https://www.npmjs.com/package/@bocker/buildkit-linux-x64) or [ARM64](https://www.npmjs.com/package/@bocker/buildkit-linux-arm64).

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
