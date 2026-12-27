# HANDOFF.md — Change of Guard

## Current state

Bocker 0.30.0 shipped on [npm](https://www.npmjs.com/package/@sugatoray-ai/bocker) with 13 companion packages. The [VM build](https://github.com/sugatoray/bocker/actions/runs/52065073514) passed both QEMU boots and produced the [release assets](https://github.com/sugatoray/bocker/releases/tag/bocker-v0.30.0). The [npm dry run](https://github.com/sugatoray/bocker/actions/runs/52078475152) passed after [#43](https://github.com/sugatoray/bocker/pull/43) fixed the missing macOS launcher directory.

[PR #44](https://github.com/sugatoray/bocker/pull/44) prepares 0.31.0. [Parent #45](https://github.com/sugatoray/bocker/issues/45) tracks seven sub-issues covering the version bump, READMEs, publishing guide, keyword tooling, root package privacy and documentation cleanup.

[PR #53](https://github.com/sugatoray/bocker/pull/53) is stacked on #44 (base `devin/1798369524-bocker-031`). Both are open. Merge #44 first, make sure that #53 then targets `master`, and merge both before 0.31.0 is published. [Parent #54](https://github.com/sugatoray/bocker/issues/54) tracks #53 with eight sub-issues (#55 to #62). GitHub closes them automatically only when #53 merges into `master`. #53 contains:

- **README banners** for all 14 packages, in `src/packages/bocker/docs/banner/`. The package READMEs load the images from `master`, so they show there only after the merge.
- **Two maintenance skills** in `skills/maint/`: `/update-banners` changes and rebuilds the banners, and `/simple-docs` rewrites guides in simple language. Neither has been tried through a real slash-command run yet.
- **Rewritten guides:** `MAINTAINERS.md`, `PUBLISH.md`, `DOCKER_DEVIATION.md`, `FEATURES.md` and the four notes in `meta/`. The feature dashboard now shows one entry for each `###` heading of `FEATURES.md`, with its lists and tables.
- **The `create-issues-update-pr` skill** from `sugatoray/aiskills`, installed for Codex and Claude Code. It has no sub-issue and is not in the pull request description.

## Verification

- All 14 locally packed manifests matched the expected keywords, versions and optional dependency pins. Each README matched its source. Release binaries and VM images still require hosted builds for 0.31.0.
- On #53, all 118 package tests (`npm test`), the three maintenance skill suites and both `tests/scripts/` suites passed locally. CI has not run on #53: it needs the `run-ci` label, and the user has not approved that yet.
- For keyword changes, run `npm ci` at the root, edit [package-keywords.yml](../../meta/package-keywords.yml), run `npm run keywords:sync` and verify with `npm run packages:check` and `npm test`.

## Next release steps

1. Follow the [publishing guide](../../meta/PUBLISH.md#running-it) after merge. Build fresh 0.31.0 VM assets and use that run's ID for the npm dry run on the same master revision.
2. Check each package's trusted publisher permissions and validation deadline. Use `stage` for staging-only access. Approve the 13 companions before the launcher. Get explicit authorization before dispatching workflows, merging or publishing.
3. Check the rendered README tabs on npmjs.com after publication. See [the open gap](GAP_CONTEXT.md#npm-readme-rendering).

## CI and other open work

- **CI does not run every package test.** The workflows skip the keyword, BuildKit package and banner suites, so a stale banner or keyword list fails only in a local `npm test`. PLAN has a ticket; the user has not decided.
- **Deviation register:** only the entries that looked doubtful were checked against the code during the rewrite, and four were stale. The others were not checked again. The same applies to `FEATURES.md`, where three were stale.
- Desktop and lint are manually gated. Successful `run-ci` label runs can save caches for the same PR. Authorized `/run-ci` comments restore only. A manual run on `master` can seed caches for other PRs. Measure reuse before considering automatic warm-ups. [CI measurements](../../meta/notes/ci/CI_SPEEDUP.md)
- The desktop workflow tests the Linux client and uploads macOS and Windows packages. The npm workflow builds both full Linux packages in `npm-linux`.
- Earlier Ubuntu validation passed 471 Rust tests and 16 shell workflows. Windows Server 2022 x64 imported the WSL2 distribution and ran containers. Native Mac and interactive Windows checks remain open.
- **cargo-deny ignores** in `deny.toml`: `chrono`, `rustls-pemfile` (via `tiny_http_dh`) and `unsafe-libyaml` (via `serde_yaml_ng`) are unmaintained with no upgrade; the user hasn't decided whether to replace them.
- **Cgroup v1 hosts** are unsupported by decision (GAP_CONTEXT); PLAN has a ticket to detect them and say so.
- **Ask first:** Engine API E6 (TLS); event log slices 2–3; CLI catch-up (`ps --filter`, digests, `rmi` in-use check); the lifecycle test leak (`bocker internal-monitor attached` processes left behind).
- **User to-dos:** run the arm64 build on arm64 hardware; phase 4 checks on a Mac (install the darwin package from the CI artifact with the main tarball; vfkit flags, virtiofs, graceful `machine stop`, `-p` ports reaching the Mac); phase 5 checks on Windows with WSL2 (the console: `-it` raw input, Ctrl+C, resizing); check rootless BuildKit with youki on a real cgroup v2 Linux host with `bocker buildkit start`; run `bocker system service --install` on a host with a user systemd instance and check that the first `docker version` starts Bocker and the first `docker build` starts BuildKit.
- **Cloud environment threads:** ECR Public rate-limited the test pulls, so its layer CDN host isn't allowed yet; `registry.k8s.io` and MCR pick regional hosts, so a session from another region may need one more host (add it to the environment and the YAML together).
- **Breaking changes to call out on release:** the [environment variable changes](../../src/packages/bocker/CHANGELOG.md#changed) (old names are ignored); `inspect` returns an array; `ps` columns changed; privileged containers are refused on user-defined networks; networked containers share one user namespace and need `uidmap`; outbound access needs `nft` and carries no ICMP; the build script was renamed; the main npm package has no binaries; macOS and Windows get a client build whose only local commands are `machine`, `system service`, `buildkit serve`, help and `--version`; `BOCKER_HOST` makes `bocker` a client.
