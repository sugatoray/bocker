# Publishing to npm

This guide tells you how to publish `@sugatoray-ai/bocker` and the `@bocker/*` packages to npmjs.com.

| You want to | Read |
| --- | --- |
| Publish a package that is not on npm yet | [First Time Publishing](#first-time-publishing) |
| Publish a new version of packages that are on npm | [Running it](#running-it), after you configure [trusted publishing](#the-publish-workflow-trusted-publishing) |
| Build the packages on your own machines | [Build and pack](#2-build-and-pack), then [Publish in dependency order](#3-publish-in-dependency-order) |

The step numbers below refer to the [build steps](MAINTAINERS.md#build-steps) in `MAINTAINERS.md`, under ["npm packaging"](MAINTAINERS.md#npm-packaging).

## 1. One-time npm setup

1. **Log in.** Run `npm login` on an account with two-factor authentication turned on.
2. **Own both scopes.** On npmjs.com, use **Add Organization**:
   - `@sugatoray-ai`: create an organization with that name, unless it is already your npm username.
   - `@bocker`: create an organization named `bocker`. Check this first. If someone else owns it, you cannot publish `@bocker/*` at all. You must then rename the scope in:
     - `scripts/platform-packages.cjs`.
     - The platform manifests.
     - The `optionalDependencies` of the launcher.
3. **Do nothing for public access.** It is already set.
   - Every manifest has `publishConfig.access: public`, `@sugatoray-ai/bocker` included. Without it, npm publishes a scoped package as private.
   - The prepack check (`scripts/check-package.cjs`) refuses a launcher without it.
   - `scripts/platform-packages.cjs` writes it into the `@bocker/*` manifests.

## First Time Publishing

In this procedure, GitHub Actions builds and checks the packages. Then a maintainer stages the tested tarballs from a local checkout, and approves them on npmjs.com. Bocker **0.30.0** was published in this way.

Before you start:

- Complete the [One-time npm setup](#1-one-time-npm-setup) for both scopes.
- Install Node.js 24, npm 11.15.0 or newer, and GitHub CLI.

### Build on GitHub

Use the same commit for both runs.

1. Run [Bocker VM image release](https://github.com/sugatoray/bocker/actions/workflows/bocker-vm-release.yml) on `master`. Check **Create a draft GitHub release with the assets**.
2. Review the draft, and publish it. The default VM downloads work only after this.
3. Copy the numeric Actions run ID from the summary of the run. The whole run must be successful, or **Bocker npm publish** refuses it.
4. Run [Bocker npm publish](https://github.com/sugatoray/bocker/actions/workflows/bocker-npm-publish.yml) on `master` with:
   - `vm_run_id` set to that ID.
   - `mode=dry-run`.
   - `tag=latest`.
5. Wait until all 14 packages pass. Then copy the npm run ID.

If the commits are different, **Bocker npm publish** stops when a file that goes into the VM image has changed. Bocker's code is one of these files.

0.30.0 was an exception to the rule about the same commit. Its [npm dry run](https://github.com/sugatoray/bocker/actions/runs/52078475152) used [VM run 52065073514](https://github.com/sugatoray/bocker/actions/runs/52065073514) from an earlier commit. This was safe because the [only change between them](https://github.com/sugatoray/bocker/pull/43) created a missing macOS output directory.

### Collect the 14 tarballs

Download the artifacts in time: within seven days of the npm run, and 14 days of the VM run.

Use a fresh checkout at the commit of the npm build. Replace the example IDs with those of your successful runs.

```bash
gh auth status
VM_RUN=52065073514
NPM_RUN=52078475152
git clone https://github.com/sugatoray/bocker.git bocker-release
cd bocker-release
git switch --detach "$(gh run view "$NPM_RUN" --json headSha --jq .headSha)"
cd src/packages/bocker
mkdir -p dist/npm
gh run download "$NPM_RUN" -n npm-linux -D dist/npm
gh run download "$NPM_RUN" -n npm-darwin-arm64 -D dist/npm
gh run download "$NPM_RUN" -n npm-darwin-x64 -D dist/npm
gh run download "$VM_RUN" -n bocker-vm-npm -D dist/npm
```

You now have 14 tarballs: eight from the Linux job, one from each Mac, and four from the VM run. GitHub CLI extracts the ZIPs automatically. Do not unpack the `.tgz` files.

**If the VM download stalls** with only ten tarballs present:

1. Stop it with Ctrl+C.
2. From `src/packages/bocker`, run the commands below. They download the 429 MB VM ZIP with authenticated curl. We did this for the first release.
3. If the transfer stops, run them again to continue it.

```bash
artifact_id=$(gh api "repos/sugatoray/bocker/actions/runs/$VM_RUN/artifacts" \
  --jq '.artifacts[] | select(.name == "bocker-vm-npm") | .id')
gh auth token --hostname github.com | sed 's/^/Authorization: Bearer /' | \
  curl -fL --progress-bar -C - -H @- -o bocker-vm-npm.zip \
    "https://api.github.com/repos/sugatoray/bocker/actions/artifacts/$artifact_id/zip"
gh api "repos/sugatoray/bocker/actions/artifacts/$artifact_id" --jq .digest
shasum -a 256 bocker-vm-npm.zip
```

4. Compare the two SHA-256 values.
5. If they match, run `unzip -n bocker-vm-npm.zip -d dist/npm`. This adds the four VM packages.

### Verify, stage and approve

First, log in and do a dry run:

```bash
npm login
npm whoami
ls -1 dist/npm/*.tgz | wc -l
node scripts/publish-npm.cjs dist/npm
```

Make sure that the count is 14, and that the dry run ends with `Dry run: nothing was published.` Then stage the same tarballs:

```bash
node scripts/publish-npm.cjs dist/npm --stage --tag latest
```

Then approve them on npmjs.com:

1. Open **Staged Packages**.
2. Approve the 13 `@bocker/*` packages with 2FA. New packages can show `0.0.0-stage` while the approval is pending.
3. Make sure that each one has the release version on `latest`.
4. Approve `@sugatoray-ai/bocker`.

Check the result:

```bash
npm view @sugatoray-ai/bocker@latest version optionalDependencies
npm install --global @sugatoray-ai/bocker@latest
bocker --version
```

The launcher, its dependency pins and the installed CLI must all show the release version.

For future releases, [configure trusted publishing](#one-time-setup-after-the-first-manual-publish).

## 2. Build and pack

A release is 14 tarballs, all at the same version. Work in `src/packages/bocker`.

For a new version:

1. Run `node scripts/bump-version.cjs NEW_VERSION`.
2. Run `npm run banner:png` at the repository root, because the banner shows the version.
3. Update both Bocker changelogs, and check the new entries of the [companion packages](MAINTAINERS.md#changelogs-of-the-companion-packages).

Before you build, check the package metadata:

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

**Build the VM images first.** The macOS and Windows clients pin them. Before you run `build-desktop.sh`, export `BOCKER_VM_IMAGE_SHA256_X64` and `BOCKER_VM_IMAGE_SHA256_ARM64` from `pins.env`.

Pack each staged platform package:

```bash
npm pack ../../platform-packages/bocker-<platform>
```

`npm pack` writes the tarball to the current directory. In the file name, a scoped name loses its `@`, and its `/` becomes a `-`:

- `@bocker/linux-x64` becomes `bocker-linux-x64-<version>.tgz`.
- `@sugatoray-ai/bocker` becomes `sugatoray-ai-bocker-<version>.tgz`.

Before you publish, test the packages:

1. Install the tarballs into a temporary prefix.
2. Check `bocker --version` and the changed commands (step 6).
3. For BuildKit, check `buildkitd --version` and `rootlesskit --version` (step 8).

## 3. Publish in dependency order

Publish the other 13 packages before the launcher (step 7):

- The launcher names the platform packages as exact-version `optionalDependencies`. If they are not on the registry, a fresh install does not find them.
- `@bocker/buildkit` depends on its two Linux packages in the same way.
- The VM packages are never dependencies, and `check-package.cjs` refuses a launcher that lists them. Publish them with the platform packages.

`scripts/publish-npm.cjs` checks the tarballs and publishes them in this order. Put all 14 tarballs in one folder (for example `dist/npm`).

First, do a dry run. Without `--publish`, the script runs `npm publish --dry-run` for each package:

```bash
node scripts/publish-npm.cjs dist/npm
```

Then publish:

```bash
node scripts/publish-npm.cjs dist/npm --publish --tag latest
```

What the script does to keep a release safe:

- Before it publishes, it refuses a missing tarball, a tarball for another version, and one that is not one of the 14 packages.
- It skips each package version that is already on the registry. If a run stops half way, run it again.
- It stops at the first publish that fails. Thus the launcher never goes up before the packages that it names.

### Staged publishing (`--stage`)

`npm publish` is the default. With `--stage` in place of `--publish`, the script runs `npm stage publish`, which needs npm 11.15.0 or later. Each version goes to the staging area of npm. Nothing is live until a maintainer approves it with 2FA, in one of these ways:

- On npmjs.com, in **Staged Packages**. You can approve up to 100 versions as one batch.
- With `npm stage approve <stage-id>`.

```bash
node scripts/publish-npm.cjs dist/npm --stage --tag latest
```

**Approve in two rounds.** npm approves each staged version separately and in no order. If one version fails, npm does not roll back the batch. The script prints this list at the end:

1. Approve the 13 other packages.
2. Make sure that they are all live.
3. Approve `@sugatoray-ai/bocker` last.

**Other facts about staging:**

- **The launcher waits for the others.** Nothing staged is live, so the script stages every package, even after a failure. It stages the launcher only if all the others are staged or already published.
- **Reruns.** The script skips published versions, but it cannot see staged ones. The trusted-publishing tokens of npm cannot run `npm stage list`.
  - A version that is already staged fails to stage again.
  - Approve or reject it on npmjs.com, then run the script again.
- **README tabs.** After you approve a staged version, npmjs.com shows its README with a delay. An empty README tab is normal at first. Wait, and then look again.
- **New packages.** If you stage a package that does not exist yet, npm publishes a public placeholder version, `0.0.0-stage`. It stays until you approve the real version.
- **Tags are fixed.** The dist-tag is part of the staged version. To change it, reject the staged version and stage it again.

### Notes for all manual publishing

- **One-time codes.** npm asks for a code when a publish needs one. A code lasts about 30 seconds.
  - If a publish fails on an expired code, run the script again. It skips the packages that are already published.
  - A granular access token with "bypass 2FA" prevents the prompts for the session.
- **Tarball paths.** Keep the `./` (or an absolute path) in front of each tarball. npm reads `dist/x.tgz` as a GitHub repository.
- **You cannot use a version again.** A published version stays taken, even after `npm unpublish`. If a tarball is wrong, bump the version and publish all 14 again.
- **Check the result.**
  - `npm view @sugatoray-ai/bocker optionalDependencies` must list every platform package at the new version.
  - After a fresh `npm install --global @sugatoray-ai/bocker`, `bocker --version` must run.

## The publish workflow (trusted publishing)

`.github/workflows/bocker-npm-publish.yml` publishes a release without a stored npm token. npm trusts the workflow of this repository through the OIDC identity token of GitHub.

### One-time setup, after the first manual publish

1. **Create the GitHub environment.** In the repository's Settings, Environments, create `npm`. The publish job runs in it.
   - To approve each publish, add required reviewers there.
   - Protection rules on a private repository need a paid GitHub plan. Without them, the environment still works.
2. **Add a trusted publisher to each of the 14 packages.** On npmjs.com, go to Packages, the package, Settings, Trusted publishing, GitHub Actions. Enter:

   | Field | Value |
   | --- | --- |
   | Organization or user | `sugatoray` |
   | Repository | `bocker` |
   | Workflow filename | `bocker-npm-publish.yml` (the file name only, exact and case-sensitive) |
   | Environment name | `npm` |
   | Allowed actions | Tick `npm publish` to use the `publish` mode of the workflow |

   - `npm stage publish` is always allowed. Trusted publishers created after 3 September 2026 allow only staging, unless you tick `npm publish`.
   - For the strictest setup, do not tick `npm publish`, and release with the `stage` mode only.
   - npm does not check these values when you save them. A typing error shows only as an `ENEEDAUTH` error when you publish.
   - A new trusted publisher must complete a successful publish within 2 days. If it does not, it expires, and you must delete it and create it again.
3. **Block tokens (optional).** Do this after the workflow has published successfully. In the settings of each package, choose "Require two-factor authentication and disallow tokens". Trusted publishing continues to work, but stolen tokens can no longer publish.

This example shows **Pending validation**, with permissions for `npm stage publish` and `npm dist-tag`. For this configuration, choose `stage` in the workflow. Check the validation deadline of your own package on npmjs.com.

![npm Trusted Publisher settings for sugatoray/bocker showing bocker-npm-publish.yml, the npm environment and pending validation](resources/images/npm-trusted-publisher.png)

### Running it

Use the same `master` commit for both workflows.

1. Run **Bocker VM image release**, with **Create a draft GitHub release with the assets**:
   - Unchecked, for a rehearsal.
   - Checked, for a release. Review the draft that it makes. The summary of the run links to it. Its notes list the image checksums and link to the 14 npm packages. The links work after the packages are on npm. Publish the GitHub release before you distribute clients that download images by default.
2. Copy the run ID from the summary of the run that made the images that you will distribute. It is also the number in the URL of the run.
   - The desktop clients embed the manifest checksums from that run.
   - The VM and youki artifacts expire after 14 days.
   - The run must be successful as a whole. It uploads the artifacts before its boot tests end.
3. Run **Bocker npm publish** with `vm_run_id` set to that ID, `mode` set to `dry-run` and `tag` set to `latest`.
4. Do the [acceptance test](UAT.md) on a Mac and on Windows, with the packages of these two runs.
   - To test the exact files that go live, use `mode=stage` in step 3 instead, and skip the run in step 5. Approve nothing and keep the GitHub release a draft until the test passes. Then publish the GitHub release, and approve the packages in [two rounds](#staged-publishing---stage).
   - If the test fails, reject the 14 staged packages on npmjs.com and delete the draft release. The version number stays free, so you can use it again after the fix.
5. Publish the packages:
   - **For the first publication,** follow [First Time Publishing](#first-time-publishing) to collect and stage the tested tarballs.
   - **For later releases,** when trusted publishing is configured, run **Bocker npm publish** again with the same `vm_run_id` and tag. Choose `stage` for approval by a maintainer, or `publish` to publish immediately.

**What the workflow does:**

- **Linux job:**
  1. It checks that the VM image run is for this version (`BOCKER_RELEASE_TAG` in its `pins.env`).
  2. It checks that nothing in the VM image has changed since that run. If something has, the job stops. Then run **Bocker VM image release** again.
  3. It takes youki from the VM image run. If youki's version, patches or build script have changed since that run, the job stops. Then run **Bocker VM image release** again.
  4. It writes the summary of the run: the version, the VM image run, the GitHub release and all inputs. The summary says so if that release is not public yet.
  5. It runs the manifest checks.
  6. It builds and packs eight packages: two Linux, three BuildKit, two Windows (pinned to the VM images) and the launcher.
  7. It runs the installed launcher.
- **macOS jobs:** they build, sign-check and pack the two macOS packages with the same pins. Then they run the installed launcher.
- **Publish job:** it runs in the environment `npm`, and it is the only job with `id-token: write`.
  1. It takes those 10 tarballs, and the four VM packages from the VM image run.
  2. It upgrades npm to 11.15.0 or later, on Node 24. Trusted publishing needs npm 11.5.1, and staged publishing needs 11.15.0. Both need Node 22.14 or later.
  3. It runs `scripts/publish-npm.cjs` in the mode that you chose.

**Notes:**

- **Provenance.** This repository and the packages are public. Thus npm automatically makes provenance attestations when GitHub Actions publishes through a trusted publisher. See [npm trusted publishing](https://docs.npmjs.com/trusted-publishers/).
- **Keep the file name.** If you rename the workflow file, every trusted publisher stops working until you update it on npmjs.com.
- **Publish from this file only.** npm checks the workflow that started the run, so a call from another workflow fails.
- **Reruns are safe.** If the publish job fails part way, run it again. It skips published versions. In `stage` mode, first approve or reject the versions that are already staged.
- **GitHub-hosted runners only.** npm does not accept trusted publishing from self-hosted runners.
