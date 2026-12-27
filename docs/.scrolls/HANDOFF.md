# HANDOFF.md — Change of Guard

## Current state

[PR #24](https://github.com/sugatoray/bocker/pull/24) merged Bocker 0.30.0 into `master` at [4be14ac](https://github.com/sugatoray/bocker/commit/4be14ac), including [CI improvements](https://github.com/sugatoray/bocker/pull/34) and [refreshed Alpine pins](https://github.com/sugatoray/bocker/pull/35). The repository is public. The npm packages await first publication.

[PR #36](https://github.com/sugatoray/bocker/pull/36) is open against `master` from `devin/1798340080-guest-permissions`. It fixes VM assembly, renames the four optional packages to `@bocker/vm-<platform>` and updates both changelogs and the release guides. Use `BOCKER_VM_IMAGE_SOURCE_TYPE=npm` to load the installed image locally. The default remains GitHub Releases. The [package README](../../src/packages/bocker/README.md#behind-a-firewall) maps each desktop client to its VM package.

## Verification (latest)

- The [first master run](https://github.com/sugatoray/bocker/actions/runs/52046223691/job/160926367106#step:7:12) built Bocker, youki, BuildKit and RootlessKit for both architectures. Step 7 failed during x64 Alpine installation with two extended attribute failures and 342 directory permission errors. The youki compiler warnings were nonfatal. The job stopped before QEMU, source bundling and artifact uploads.
- Reproduced the errors locally. With elevated assembly permissions, real Alpine installs for x64 and ARM64 passed, all eight checksums verified and source inventory generation succeeded. Native binaries were stand-ins. Earlier QEMU results predate these Alpine pins.
- The VM rename passed 100 Node package tests, 53 Rust client and machine tests and 56 Python image, release and licence tests, with five skips. The documentation follow-up passed 89 overlapping Node tests, including version bumps. Package metadata checks, formatting and workflow lint passed with the existing Intel runner label exception.

## Next release steps

1. Once [PR #36](https://github.com/sugatoray/bocker/pull/36) reaches `master`, run **Bocker VM image release** with draft creation unchecked. Verify both QEMU self-tests, corresponding sources, licences and both artifact uploads. The renamed workflow needs to be on the default branch for manual dispatch.
2. For release, create and review the draft from the same revision. The `bocker-vm-release` artifact contains `pins.env`. The `bocker-vm-npm` artifact contains four VM tarballs. Use the draft-producing run's ID as `vm_run_id` in **Bocker npm publish** with `mode=dry-run` so client pins match the released images.
3. Follow the [publishing guide](../../meta/PUBLISH.md#running-it). Publish the GitHub release before distributing clients that download images. The first npm publication is manual, with the launcher last among 14 packages. Configure trusted publishing per package afterward. Get explicit authorization before dispatching workflows, merging or publishing.

## CI and other open work

- Desktop and lint are manually gated. Successful `run-ci` label runs can save caches for the same PR. Authorized `/run-ci` comments restore only. A manual run on `master` can seed caches for other PRs. Measure reuse before considering automatic warm-ups. [CI measurements](../../meta/notes/ci/CI_SPEEDUP.md)
- The desktop workflow tests the Linux client and uploads macOS and Windows packages. The npm workflow builds both full Linux packages in `npm-linux`.
- Earlier Ubuntu validation passed 471 Rust tests and 16 shell workflows. Windows Server 2022 x64 imported the WSL2 distribution and ran containers. Native Mac and interactive Windows checks remain open.
- **cargo-deny ignores** in `deny.toml`: `chrono`, `rustls-pemfile` (via `tiny_http_dh`) and `unsafe-libyaml` (via `serde_yaml_ng`) are unmaintained with no upgrade; the user hasn't decided whether to replace them.
- **Cgroup v1 hosts** are unsupported by decision (GAP_CONTEXT); PLAN has a ticket to detect them and say so.
- **Ask first:** Engine API E6 (TLS); event log slices 2–3; CLI catch-up (`ps --filter`, digests, `rmi` in-use check); the lifecycle test leak (`bocker internal-monitor attached` processes left behind).
- **User to-dos:** run the arm64 build on arm64 hardware; phase 4 checks on a Mac (install the darwin package from the CI artifact with the main tarball; vfkit flags, virtiofs, graceful `machine stop`, `-p` ports reaching the Mac); phase 5 checks on Windows with WSL2 (the console: `-it` raw input, Ctrl+C, resizing); check rootless BuildKit with youki on a real cgroup v2 Linux host with `bocker buildkit start`; run `bocker system service --install` on a host with a user systemd instance and check that the first `docker version` starts Bocker and the first `docker build` starts BuildKit.
- **Cloud environment threads:** ECR Public rate-limited the test pulls, so its layer CDN host isn't allowed yet; `registry.k8s.io` and MCR pick regional hosts, so a session from another region may need one more host (add it to the environment and the YAML together).
- **Breaking changes to call out on release:** the [environment variable changes](../../src/packages/bocker/CHANGELOG.md#changed) (old names are ignored); `inspect` returns an array; `ps` columns changed; privileged containers are refused on user-defined networks; networked containers share one user namespace and need `uidmap`; outbound access needs `nft` and carries no ICMP; the build script was renamed; the main npm package has no binaries; macOS and Windows get a client build whose only local commands are `machine`, `system service`, `buildkit serve`, help and `--version`; `BOCKER_HOST` makes `bocker` a client.
