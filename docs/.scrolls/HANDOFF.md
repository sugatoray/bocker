# HANDOFF.md — Change of Guard

## Current state

PR #110 (`claude/funny-gates-pgspc0` into `codex/add_bocker`, which is PR #109 into `master`) is open with 88 commits. The user does not want to merge yet. The PR description draft lists every change and calls out each deviation.

The user wants Bocker to work like Docker Desktop: one `npm install` on Linux, macOS and Windows (`docs/design/desktop-platforms.md`, five phases; phases 1–3 done). Bocker also serves the Docker Engine API (`bocker system service`, slices E1–E5 done; `docs/design/engine-api.md`).

**In progress: shipping BuildKit as a buildx remote builder** (option C in `docs/design/buildkit.md`, approved by the user, Red/Green throughout), so `docker build` works without `DOCKER_BUILDKIT=0`. Done this session:

1. **`5657819` youki as BuildKit's worker.** The guest image's self-test runs rootless `buildkitd` (`--oci-worker=true --oci-worker-binary=/usr/local/bin/youki`) under RootlessKit on cgroup v2, builds a Dockerfile `RUN` step, and loads and runs the result with Bocker, on x86-64 and arm64.
2. **`fcbc604` optional npm packages** (the user chose npm so it installs where `github.com` is blocked, a package installed on request, and no runc). `@sugatoray-ai/bocker-buildkit` pins `-linux-x64` and `-linux-arm64`, which carry the unmodified `buildkitd` and `rootlesskit` with their licences (46 MB and 43 MB packed). `scripts/buildkit.pins` holds versions and digests; `scripts/fetch-buildkit.sh x64|arm64` checks downloads into `native/buildkit-linux-<arch>/`; `scripts/stage-buildkit-package.cjs main|linux-x64|linux-arm64` writes `npm/buildkit*/`. The guest build takes the same files (Alpine's `rootlesskit` is gone) and no longer reaches GitHub.
3. **`b2cc667` finding BuildKit** and **`10b274c` the rename to `bocker buildkit info`** (the user asked; no `bocker info` or `bocker system info` existed). `bin/bocker.cjs` passes the installed package as `BOCKER_BUILDKIT_PACKAGE`; `src/buildkit.rs` takes each binary from `BOCKER_BUILDKITD`/`BOCKER_ROOTLESSKIT`, that package (exact platform and version), a checkout's `native/buildkit-linux-<arch>/`, then `PATH`, and `info` prints paths, sources and versions, noting versions other than the pins. Naming rationale (why `bocker buildkit`, not `bocker buildx`) is in the design note.

Earlier this session: `builder prune` and the build cache in `/system/df` and `/build/prune` (`0ecb487`), the builder gaps (`9bc0bab`, `063dd4e`, `8d97c2d`, `2f996a3`), and the time-boxed BuildKit check (`03a2303`).

No new Docker deviation came from the BuildKit steps; `DOCKER_BUILDKIT=0` stays in the "Engine API builds" row until the builder is registered.

## Verification (latest)

- **Rust**, built as root and run as user `tester` (Bocker refuses root): unit tests 69; buildkit 8, build_mounts 3, engine_api 50, features 41 (under umask 077 and 022), standalone 31 (one test needs `cargo` on `PATH`, so it passes only as root), container_files 10, lifecycle 73, network_holder 9, container_networks 15, local_registry 12, oci_archive 3, registry_push 10, bridge 7. Clippy: the same 6 warnings (engine_api.rs ×3, bridge/paths.rs, builder.rs, layers.rs).
- **Node**: 38 (`platform_packages.cjs`, `buildkit_packages.cjs`, `attach_launcher.cjs`).
- **Guest image**: `BOCKER_GUEST_BUILD="x64 arm64" python3 tests/packages/bocker/guest_image.py`, 15 tests including both architectures built and booted under QEMU (about a minute per boot on x64, two on arm64, without KVM) with the BuildKit self-test passing.
- **By hand**: all four tarballs (main, x64, BuildKit, BuildKit-x64) installed into one npm prefix; the installed `bocker buildkit info` found BuildKit v0.35.2 and RootlessKit 2.3.6 through the launcher.
- **Host limits**: this cloud host has cgroup v1, so real youki (and BuildKit with youki) runs only in the QEMU guest. Docker CLI 29.9.3 with buildx v0.39.0 and Compose v5.7.1 is installed for Engine API tests.

## Open work

- **BuildKit, next step (awaiting the user's go-ahead):** `bocker buildkit start` and `stop`, rootless under RootlessKit, one instance per user, socket under `$XDG_RUNTIME_DIR/bocker/`, logs, stale-socket cleanup, and running state (PID, socket) in `bocker buildkit info`. Test with a stand-in `buildkitd` here and the real one in the guest. Then register the buildx remote builder (`default-load=true`, with E6's Docker context; check `docker buildx inspect bocker`), and drop `DOCKER_BUILDKIT=0` from the docs and the deviation register. Later: whether `bocker build` uses BuildKit.
- **Cgroup v1 hosts** are unsupported by decision (GAP_CONTEXT); PLAN has a ticket to detect them and say so.
- **Ask first:** Engine API E6 (the API through the VM, `docker context`, on-demand start, TLS); event log slices 2–3; CLI catch-up (`ps --filter`, digests, `rmi` in-use check); the lifecycle test leak (`bocker internal-monitor attached` processes left behind); phase 4 (macOS, needs the user's Mac) and phase 5 (Windows/WSL2); publishing (nothing is on npm yet; guest images need their GPL sources published alongside).
- **User to-dos:** run `shared_namespace.sh` on a Linux machine; run the arm64 build on arm64 hardware; phase 4 checks on a Mac; check rootless BuildKit with youki on a real cgroup v2 Linux host once supervision lands.
- **Breaking changes to call out on release:** `inspect` returns an array; `ps` columns changed; privileged containers are refused on user-defined networks; networked containers share one user namespace and need `uidmap`; outbound access needs `nft` and carries no ICMP; the build script was renamed; the main npm package has no binaries; `BOCKER_HOST` makes `bocker` a client.
