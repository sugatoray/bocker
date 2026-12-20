# Publishing to npm

How to publish `@sugatoray-ai/bocker` and the `@bocker/*` packages to npmjs.com. Building and checking the packages is covered in [MAINTAINERS.md](MAINTAINERS.md#npm-packaging) ("npm packaging"). The step numbers below refer to that list.

There is no publish workflow yet. The `bocker-desktop` and `Bocker guest release` workflows only build artifacts, so publishing is done by hand. As of December 2026, nothing has been published (the registry returns 404 for every package name).

## 1. One-time npm setup

1. **Log in.** Run `npm login` on an account with two-factor authentication turned on.
2. **Own both scopes.** On npmjs.com, use **Add Organization**:
   - `@sugatoray-ai`: create an organization with that name, unless it is already your npm username.
   - `@bocker`: create an organization named `bocker`. If someone else owns it, `@bocker/*` cannot be published at all. The scope would then have to be renamed in `scripts/platform-packages.cjs`, the platform manifests and the launcher's `optionalDependencies`. Check this first.
3. **Public access is already set.** Every manifest, `@sugatoray-ai/bocker` included, has `publishConfig.access: public`. Without it, npm publishes a scoped package as private. The prepack check (`scripts/check-package.cjs`) refuses a launcher without it, and `scripts/platform-packages.cjs` writes it into the `@bocker/*` manifests.

## 2. Build and pack

A release is 14 tarballs, all at the same version. Work in `src/packages/bocker`. After bumping `version` in `package.json`:

```bash
node scripts/sync-platform-packages.cjs
```

| Package | Where it is built |
|---|---|
| `@bocker/linux-x64`, `@bocker/linux-arm64` | Linux only: `scripts/build-linux.sh <arch>` (step 1), then `node scripts/stage-platform-package.cjs linux-<arch>` (step 2) |
| `@bocker/buildkit`, `@bocker/buildkit-linux-x64`, `@bocker/buildkit-linux-arm64` | Any machine: `scripts/fetch-buildkit.sh <arch>` and `node scripts/stage-buildkit-package.cjs` (step 8) |
| `@bocker/guest-darwin-arm64`, `-darwin-x64`, `-win32-x64`, `-win32-arm64` | The `Bocker guest release` workflow's `bocker-guest-npm` artifact; keep its `pins.env` too (step 9) |
| `@bocker/darwin-arm64`, `@bocker/darwin-x64` | A Mac: `scripts/build-desktop.sh <platform>`, with the guest pins set (step 3) |
| `@bocker/win32-x64`, `@bocker/win32-arm64` | Any machine with cargo-zigbuild: `scripts/build-desktop.sh <platform>`, with the guest pins set (step 3) |
| `@sugatoray-ai/bocker` | `npm pack` in the package directory (step 4) |

The guest release must come before the macOS and Windows clients. Export `BOCKER_GUEST_IMAGE_SHA256_X64` and `BOCKER_GUEST_IMAGE_SHA256_ARM64` from `pins.env` before running `build-desktop.sh`, so the clients pin those images.

Pack each staged platform package:

```bash
npm pack ../../platform-packages/bocker-<platform>
```

`npm pack` writes the tarball to the current directory. Scoped names lose their `@` and get a `-` in place of the `/`: `@bocker/linux-x64` becomes `bocker-linux-x64-<version>.tgz`, and `@sugatoray-ai/bocker` becomes `sugatoray-ai-bocker-<version>.tgz`.

Before publishing, install the tarballs into a temporary prefix and check `bocker --version` and the changed commands (step 6). For BuildKit, check `buildkitd --version` and `rootlesskit --version` (step 8).

## 3. Publish in dependency order

The launcher names the platform packages as exact-version `optionalDependencies`, so those must be on the registry before the launcher, or a fresh install fails to find them (step 7). Likewise `@bocker/buildkit` depends on its two Linux packages. The guest packages are never dependencies, so `check-package.cjs` refuses a launcher that lists them, but they are published with the platform packages.

To preview a tarball first (optional):

```bash
npm publish --dry-run ./bocker-linux-x64-<version>.tgz
```

1. Platform, guest and BuildKit platform packages:

   ```bash
   for t in bocker-linux-*.tgz bocker-darwin-*.tgz bocker-win32-*.tgz bocker-guest-*.tgz bocker-buildkit-linux-*.tgz; do npm publish "./$t" --otp=<code>; done
   ```

2. The BuildKit package:

   ```bash
   npm publish ./bocker-buildkit-<version>.tgz --otp=<code>
   ```

3. The launcher, last:

   ```bash
   npm publish ./sugatoray-ai-bocker-<version>.tgz --otp=<code>
   ```

Notes:

- **One-time codes.** A code lasts about 30 seconds, so a loop over 13 tarballs can outlive it. Rerun the loop for the tarballs that did not go up, or use a granular access token with "bypass 2FA" for the session.
- **Tarball paths.** Keep the `./` (or an absolute path) in front of each tarball. npm reads `dist/x.tgz` as a GitHub repository.
- **Versions cannot be reused.** A published version stays taken even after `npm unpublish`. If any tarball is wrong, bump the version and publish all 14 again.
- **Check the result.** Afterwards, `npm view @sugatoray-ai/bocker optionalDependencies` should list every platform package at the new version. A fresh `npm install --global @sugatoray-ai/bocker` should then run `bocker --version`.

## Later: a publish workflow

A GitHub Actions workflow could do all of this using npm **trusted publishing**: GitHub OIDC with `npm publish --provenance`, and no stored token. It would build the Linux and Windows packages on Linux runners and the darwin packages on a macOS runner, take the guest packages from the guest release, and publish in the order above. Until that exists, follow this file.
