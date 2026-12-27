# Publishing to npm

How to publish `@sugatoray-ai/bocker` and the `@bocker/*` packages to npmjs.com. Building and checking the packages is covered in [MAINTAINERS.md](MAINTAINERS.md#npm-packaging) ("npm packaging"). The step numbers below refer to that list.

Releases are published by the **Bocker npm publish** workflow (`.github/workflows/bocker-npm-publish.yml`) with npm trusted publishing, described in the last section. npm only lets you set up trusted publishing for a package that already exists, so the **first** publish of each package is done by hand with the steps below. As of December 2026, nothing has been published (the registry returns 404 for every package name).

## 1. One-time npm setup

1. **Log in.** Run `npm login` on an account with two-factor authentication turned on.
2. **Own both scopes.** On npmjs.com, use **Add Organization**:
   - `@sugatoray-ai`: create an organization with that name, unless it is already your npm username.
   - `@bocker`: create an organization named `bocker`. If someone else owns it, `@bocker/*` cannot be published at all. The scope would then have to be renamed in `scripts/platform-packages.cjs`, the platform manifests and the launcher's `optionalDependencies`. Check this first.
3. **Public access is already set.** Every manifest, `@sugatoray-ai/bocker` included, has `publishConfig.access: public`. Without it, npm publishes a scoped package as private. The prepack check (`scripts/check-package.cjs`) refuses a launcher without it, and `scripts/platform-packages.cjs` writes it into the `@bocker/*` manifests.

## 2. Build and pack

A release is 14 tarballs, all at the same version. Work in `src/packages/bocker`. For a new version, run `node scripts/bump-version.cjs NEW_VERSION` and update both changelogs. Check package metadata before building.

```bash
node scripts/sync-platform-packages.cjs --check
```

| Package | Where it is built |
|---|---|
| `@bocker/linux-x64`, `@bocker/linux-arm64` | Linux only: `scripts/build-linux.sh <arch>` (step 1), then `node scripts/stage-platform-package.cjs linux-<arch>` (step 2) |
| `@bocker/buildkit`, `@bocker/buildkit-linux-x64`, `@bocker/buildkit-linux-arm64` | Any machine: `scripts/fetch-buildkit.sh <arch>` and `node scripts/stage-buildkit-package.cjs` (step 8) |
| `@bocker/vm-darwin-arm64`, `-darwin-x64`, `-win32-x64`, `-win32-arm64` | The **Bocker VM image release** workflow uploads the tarballs in `bocker-vm-npm` and `pins.env` in `bocker-vm-release` (step 9) |
| `@bocker/darwin-arm64`, `@bocker/darwin-x64` | A Mac: `scripts/build-desktop.sh <platform>`, with the VM image pins set (step 3) |
| `@bocker/win32-x64`, `@bocker/win32-arm64` | Any machine with cargo-zigbuild: `scripts/build-desktop.sh <platform>`, with the VM image pins set (step 3) |
| `@sugatoray-ai/bocker` | `npm pack` in the package directory (step 4) |

The VM image release must come before the macOS and Windows clients. Export `BOCKER_VM_IMAGE_SHA256_X64` and `BOCKER_VM_IMAGE_SHA256_ARM64` from `pins.env` before running `build-desktop.sh`, so the clients pin those images.

Pack each staged platform package:

```bash
npm pack ../../platform-packages/bocker-<platform>
```

`npm pack` writes the tarball to the current directory. Scoped names lose their `@` and get a `-` in place of the `/`: `@bocker/linux-x64` becomes `bocker-linux-x64-<version>.tgz`, and `@sugatoray-ai/bocker` becomes `sugatoray-ai-bocker-<version>.tgz`.

Before publishing, install the tarballs into a temporary prefix and check `bocker --version` and the changed commands (step 6). For BuildKit, check `buildkitd --version` and `rootlesskit --version` (step 8).

## 3. Publish in dependency order

The launcher names the platform packages as exact-version `optionalDependencies`, so those must be on the registry before the launcher, or a fresh install fails to find them (step 7). Likewise `@bocker/buildkit` depends on its two Linux packages. The VM packages are never dependencies, so `check-package.cjs` refuses a launcher that lists them, but they are published with the platform packages.

Put all 14 tarballs in one folder (say `dist/npm`), then let `scripts/publish-npm.cjs` check and publish them in that order. Without `--publish` it is a dry run (`npm publish --dry-run` for each):

```bash
node scripts/publish-npm.cjs dist/npm
```

```bash
node scripts/publish-npm.cjs dist/npm --publish --tag latest
```

Before publishing anything, it refuses a missing tarball, one for another version, and one that isn't one of the 14 packages. It skips any package version already on the registry, so a run that stopped half way can simply be run again. It stops at the first failed publish, so the launcher never goes up before the packages it names.

### Staged publishing (`--stage`)

`npm publish` stays the default. With `--stage` instead of `--publish`, the script runs `npm stage publish` (npm 11.15.0 or later): each version goes to npm's staging area, and nothing is live until a maintainer approves it with 2FA, on npmjs.com (**Staged Packages**, where up to 100 versions can be approved as one batch) or with `npm stage approve <stage-id>`.

```bash
node scripts/publish-npm.cjs dist/npm --stage --tag latest
```

- **Approve in two rounds.** npm approves each staged version on its own, with no ordering, and a batch is not rolled back if one version fails. So approve the 13 other packages first, check they are all live, and approve `@sugatoray-ai/bocker` last. The script prints this list at the end.
- **The launcher waits for the others.** Since nothing staged is live, the script stages every package even after a failure, but it stages the launcher only if all the others were staged or are already published.
- **Reruns.** Published versions are skipped, but the script can't see staged ones: npm's trusted-publishing tokens can't run `npm stage list`. A version that is already staged fails to stage again; approve or reject it on npmjs.com, then rerun.
- **New packages.** Staging a package that doesn't exist yet publishes a public placeholder version, `0.0.0-stage`, until the real version is approved.
- **Tags are fixed.** The dist-tag is part of the staged version. To change it, reject the staged version and stage it again.

Notes:

- **One-time codes.** npm asks for a code when a publish needs one, and a code lasts about 30 seconds. If a publish fails on an expired code, run the script again: what already went up is skipped. A granular access token with "bypass 2FA" avoids the prompts for the session.
- **Tarball paths.** Keep the `./` (or an absolute path) in front of each tarball. npm reads `dist/x.tgz` as a GitHub repository.
- **Versions cannot be reused.** A published version stays taken even after `npm unpublish`. If any tarball is wrong, bump the version and publish all 14 again.
- **Check the result.** Afterwards, `npm view @sugatoray-ai/bocker optionalDependencies` should list every platform package at the new version. A fresh `npm install --global @sugatoray-ai/bocker` should then run `bocker --version`.

## The publish workflow (trusted publishing)

`.github/workflows/bocker-npm-publish.yml` publishes a release without a stored npm token: npm trusts this repository's workflow through GitHub's OIDC identity token.

### One-time setup, after the first manual publish

1. **GitHub environment.** In the repository's Settings, Environments, create `npm`. The publish job runs in it, so you can add required reviewers there to approve each publish (protection rules on a private repository need a paid GitHub plan; without them the environment still works).
2. **Trusted publisher on each package.** On npmjs.com, for each of the 14 packages: Packages, the package, Settings, Trusted publishing, GitHub Actions. Enter:
   - Organization or user: `sugatoray`
   - Repository: `bocker`
   - Workflow filename: `bocker-npm-publish.yml` (the file name only, exact and case-sensitive)
   - Environment name: `npm`
   - Allowed actions: tick `npm publish` for the workflow's `publish` mode. `npm stage publish` is always allowed. Trusted publishers created after 3 September 2026 allow only staging unless `npm publish` is ticked. For the strictest setup, leave `npm publish` unticked and release with the `stage` mode only.

   npm doesn't check these when you save them, so a typo shows up only as an `ENEEDAUTH` error at publish time. A new trusted publisher must complete a successful publish within 2 days, or it expires and has to be deleted and created again.
3. **Optional, once the workflow has published successfully:** in each package's settings, choose "Require two-factor authentication and disallow tokens". Trusted publishing keeps working, and stolen tokens can no longer publish.

### Running it

Use the same `master` commit for both workflows.

1. Run **Bocker VM image release**. Leave **Create a draft GitHub release with the assets** unchecked for a rehearsal. For release, check it and review the resulting draft. Publish the GitHub release before distributing clients that download images by default.
2. Copy the numeric run ID from the URL of the run that produced the images you intend to distribute. The desktop clients embed the manifest checksums from that run. Both VM artifacts expire after 14 days.
3. Run **Bocker npm publish** with `vm_run_id` set to that ID, `mode` set to `dry-run` and `tag` set to `latest`.
4. For first publication, extract the four tarballs from `bocker-vm-npm` in the VM run and the ten from `npm-linux`, `npm-darwin-arm64` and `npm-darwin-x64` in the npm run into one `dist/npm` directory. The npm run keeps these artifacts for seven days. Follow [Publish in dependency order](#3-publish-in-dependency-order) to publish manually.
5. For subsequent releases with trusted publishing configured, repeat **Bocker npm publish** with the same `vm_run_id` and tag. Choose `stage` for maintainer approval or `publish` for immediate publication.

What it does:

- **Linux job:** checks the VM image run is for this version (`BOCKER_RELEASE_TAG` in its `pins.env`), runs the manifest checks, builds and packs the two Linux packages, the three BuildKit packages, the two Windows packages (pinned to the VM images) and the launcher, and runs the installed launcher.
- **macOS jobs:** build, sign-check and pack the two macOS packages with the same pins, and run the installed launcher.
- **Publish job** (environment `npm`, the only job with `id-token: write`): takes those 10 tarballs plus the four VM packages from the VM image run, upgrades npm to 11.15.0 or later on Node 24 (trusted publishing needs npm 11.5.1 and staged publishing 11.15.0, both with Node 22.14 or later), and runs `scripts/publish-npm.cjs` in the chosen mode.

Notes:

- **Provenance.** This repository and the packages are public. When GitHub Actions publishes through a trusted publisher, npm automatically generates provenance attestations. [npm trusted publishing](https://docs.npmjs.com/trusted-publishers/)
- **Keep the file name.** Renaming the workflow file breaks every trusted publisher until they are updated on npmjs.com. The publish must also run in this file itself: npm checks the workflow that started the run, so calling it from another workflow fails.
- **Reruns are safe.** If the publish job fails part way, rerun it: published versions are skipped. In `stage` mode, approve or reject what was already staged first.
- **GitHub-hosted runners only.** npm doesn't accept trusted publishing from self-hosted runners.
