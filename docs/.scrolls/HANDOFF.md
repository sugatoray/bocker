# HANDOFF.md — Change of Guard

## Current state · 31 December 2026

**0.34.0 is live** on npm for all 14 packages and on [GitHub](https://github.com/sugatoray/bocker/releases/tag/bocker-v0.34.0) for the VM images. **0.35.0 is in preparation** on [#274](https://github.com/sugatoray/bocker/pull/274), the eighth PR in stack #269. The stack is open against `master`.

The stack adds [`bocker ui`](../../src/packages/bocker/README.md#use-the-browser-interface), including the dashboard, Explore, My registry, themes and VM shell. [#230](https://github.com/sugatoray/bocker/pull/230) adds the Mac acceptance script. The release commit [06adcea](https://github.com/sugatoray/bocker/commit/06adceabc4294bbc64ecb28a2e063b98e5a87bff) updates the Rust CLI, 14 npm packages, dependency pins, changelogs, banner, CLI tour and acceptance guide.

## Verification

- **Release commit on Linux.** The engine and client builds both printed `bocker 0.35.0`. Rust unit tests passed in both builds (138 engine, 49 client, one ignored in each). All 142 npm and 206 Python tests passed. Package, banner and tour checks passed. The [CLI tour](../../src/packages/bocker/docs/cli-tour/cli-tour.html) records help and real container sessions with 0.35.0 and youki 0.8.0 from `@bocker/linux-x64@0.34.0`.
- **Hosted CI.** The [successful run](https://github.com/sugatoray/bocker/actions/runs/52956461184) covered [#230](https://github.com/sugatoray/bocker/pull/230) at `0168d2c`, before the bump. All 11 checks passed, including Chromium and WebKit on Linux. The release PR has no hosted checks yet. Ask before applying `run-ci`.
- **Two earlier failures.** Playwright could receive the events request after the page showed a running engine. The test now waits for each request and closes outstanding streams during teardown. The [Apple silicon stream cleanup timeout](https://github.com/sugatoray/bocker/actions/runs/52953419008/job/163948403523?pr=230#step:7:327) remains unexplained. The mux test passed 65 Linux stress runs and the hosted rerun with its original five-second limit.

## Next steps for 0.35.0

1. After the stack merges, run **Bocker VM image release** on `master` with a draft release. Wait for both architectures to pass their boot tests. Keep `master` at the same commit through npm publication.
2. Use the successful VM run ID for **Bocker npm publish** in `stage` mode. Keep all 14 packages pending approval and the GitHub release in draft during [acceptance testing](../../meta/UAT.md).
3. Test the matching artifacts on Apple silicon and Windows with WSL2. The [Mac script](../../scripts/uat_mac.sh) covers steps 3–20 and 24 with its own VM. Its end-to-end run is pending. Use the manual setup for the browser checks in Mac step 26 and Windows step 23. Verify the dashboard, image list, VM shell, stop and start, and that closing the page leaves the VM running.
4. After acceptance and publication approval, follow the [publishing guide](../../meta/PUBLISH.md#running-it). Publish the GitHub release, approve the 13 companion packages, then the launcher. Verify the release assets and npm versions before updating [FEATURES](../../meta/FEATURES.md), [PLAN](PLAN.md) and the [dashboard](../feature-dashboard.html).

## For 0.36.0

`bocker build` copies files with holes, and warns before it reads 1 GB or more from the context. Merge this only after 0.35.0 is live: `master` must stay at the release commit until then. It is not checked on a Mac.

## Other open work

- Keep the native acceptance tickets in [PLAN](PLAN.md) open until the user confirms the results. The earlier Apple silicon run covered part of 0.33.1. Windows console input, Docker tools through WSL2 and Windows on Arm still need native checks.
- Check the Linux arm64 build on hardware, rootless BuildKit on a cgroup v2 host and socket activation on a host with user systemd. The `detach_keys_end_attach_without_a_terminal` test can leave a container and monitor behind.
- Review youki 0.9.0 and RootlessKit 3.x together for a later VM build. The maintainer handles `gh actions-lock`. Decisions remain open on the cargo-deny exceptions, Engine API TLS, saved exec sessions and using BuildKit for `bocker build`.
- ECR Public rate limits prevented verification of its layer CDN. Regional endpoints for Kubernetes and MCR can vary. Keep the cloud environment and its YAML in sync when adding hosts.
