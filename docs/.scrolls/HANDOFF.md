# HANDOFF.md — Change of Guard

## Current state

PR #110 (`claude/funny-gates-pgspc0` into `codex/add_bocker`) is open. The user does not want to merge yet.

The user wants Bocker to work like Docker Desktop: one `npm install` on Linux, macOS and Windows. The plan is `docs/design/desktop-platforms.md`, in five phases. **Phases 1–3 are done.**

- **Phase 1 (packages).** The main package installs everywhere and pins `@sugatoray-ai/bocker-linux-x64` and `-linux-arm64` as optional dependencies. `bin/platform.cjs` finds the binary. `scripts/build-linux.sh x64|arm64` builds it, and `scripts/stage-platform-package.cjs` stages it. On macOS and Windows the launcher still explains that the VM isn't available and exits with status 125.
- **Phase 2 (guest image), commit `b57317f`.**
  - **Build.** `scripts/build-guest.sh [--update-lock] x64|arm64` installs Alpine 3.22 packages with a pinned `apk.static`, from `guest/alpine-<arch>.lock`, verified by Alpine's keys. It adds `native/linux-<arch>/` and the files in `guest/`.
  - **Output** (`dist/guest/linux-<arch>/`, ignored): `vmlinuz` (x64) or `Image` (arm64, unwrapped from zboot), `initramfs.gz`, `rootfs.tar.gz`, `manifest.json` and `SHA256SUMS`, written reproducibly by `scripts/guest-archive.py`.
  - **`guest/init`:**
    1. switches to a tmpfs root (for `pivot_root`);
    2. mounts cgroup v2 and loads `guest/modules`;
    3. starts DHCP;
    4. formats and mounts the data disk (`bocker.data=`, default `/dev/vda`);
    5. mounts each `bocker.share=TAG:PATH` with virtiofs;
    6. delegates `/sys/fs/cgroup/bocker` to user `bocker` (uid 1000, subordinate IDs 100000–165535);
    7. hands over to busybox init. Init runs `guest/agent` (the bridge on vsock 1024) and `guest/selftest` (only with `bocker.selftest=1`).
  - **Boot.** `scripts/boot-guest-qemu.sh` boots an image under QEMU.
- **Phase 3 (bridge), commit `001c1d4`.**
  - **Modules.** `src/bridge/` has `protocol.rs` (frames), `paths.rs` (`BOCKER_SHARES` rewriting through the clap definition), `client.rs` (`BOCKER_HOST`, raw terminal, a `sigwait` thread, the environment filter) and `agent.rs` (`bocker guest-agent --listen unix:PATH|vsock:PORT`, hidden `--exec`, pipes or a pty with `setsid` and `TIOCSCTTY`).
  - **Wiring.** `main()` checks `BOCKER_HOST` before clap parses anything.
- **Engine API, slices E1 and E2.** The user asked for the Engine API server in the plan with Red/Green TDD, then for E2.
  - **Plan.** `docs/design/engine-api.md` plans slices E1 to E6, and PLAN has the item.
  - **E1 (commit `7842131`).** `src/engine_api.rs` adds `bocker system service [-H unix:///PATH]`: tiny_http on a 0600 Unix socket, default `$XDG_RUNTIME_DIR/bocker/docker.sock`. It serves `/_ping`, `/version` and `/info`, reports API 1.47, accepts 1.24 and later, and returns Docker's error messages. `main.rs` gained `#![recursion_limit = "256"]` for the large `json!` in `info`.
  - **E2 (commit `76d1023`).** Read-only `GET /images/json`, `/images/{name}/json` and `/history`, `/containers/json` (`all`, filters `id`, `name`, `label`, `status`), `/containers/{id}/json`, `/networks`, `/networks/{id}`, `/volumes`, `/volumes/{name}` and `/system/df`, with Docker's 404 messages and 400 `invalid filter '<key>'`.
    - `src/engine_api/read.rs` has the handlers, `Query` and filter parsing; `ApiError` in `engine_api.rs` carries the HTTP status.
    - `src/containers/engine.rs` builds container summaries and inspect documents and owns the `ps` status text, which `ps` now calls.
    - `image_list::select` reuses the CLI's image filters for `/images/json` and `/system/df`.
  - **Deviations.** DOCKER_DEVIATION has "Engine API server" (E1) and "Engine API objects" (E2: no `bridge` network, `Cmd` holds the whole command, empty `RepoDigests`, `SizeRw` is the whole root filesystem, filter subset). Call both out in the PR.
- **Docs.** The design note has phase 2 and phase 3 sections. These are updated too:
  - MAINTAINERS (layout, tests, release step 7);
  - FEATURES;
  - DOCKER_DEVIATION (a new "Remote client" row; call it out in the PR);
  - the parity table;
  - the README;
  - THIRD_PARTY (a guest image licence section);
  - both changelogs;
  - the dashboard.

## Verification

- **Engine API.** `engine_api.rs`: 11 tests. The 5 E2 tests all failed first (404), now pass, including the real `docker` CLI round trip (`images`, `image inspect`, `history`, `ps`, `inspect`, `network ls`/`inspect`, `volume ls`/`inspect`, `system df`, and `inspect nope`). The CLI is `/usr/bin/docker` 29.9.3, which negotiates down to API 1.47. The binary has 49 unit tests. After E2, every Rust suite below was rerun and passes.

- **Guest image.** `BOCKER_GUEST_BUILD="x64 arm64" python3 tests/packages/bocker/guest_image.py`: 14 pass. The fast tests failed first.
  - Both architectures boot twice under QEMU without KVM, in about 10 s on x64 and 40 s on arm64.
  - The data disk is formatted on the first boot and reused on the second.
  - A rootless container prints its message.
  - The memory limit reads 67108864.
  - The bridge over vsock loopback returns `bocker 0.3.0` and exit status 1.
- **Reproducibility.** Two consecutive builds gave identical checksums.
- **Bridge tests.** `bridge.rs`: 7 pass, and all failed first. 15 repeated runs passed. The unit tests (protocol, paths and client) bring the binary's unit tests to 45, all passing.
- **Rust suites, as `tester`.** All pass:

  | Suite | Result |
  |---|---|
  | container_files | 10 |
  | features | 37 |
  | lifecycle | 73 |
  | network_holder | 9 |
  | container_networks | 15 |
  | local_registry | 12 |
  | oci_archive | 3 |
  | registry_push | 10 |
  | bridge | 7 |
  | standalone | 30 as `tester`, 31 as root |

  The one standalone test that fails as `tester` needs `cargo` on `PATH`, which `tester` doesn't have; it passes as root.
- **Node tests.** 25 pass, including a new check that staged notices rewrite `guest/` links.
- **Native binaries** were rebuilt for both architectures. `codeload` refused youki again, so `BOCKER_YOUKI_ARCHIVE` pointed at the `git archive` copy (see WISDOM).

## Open work

- **E2 deviation review (waiting for the user's go-ahead).** Four of the five "Engine API objects" deviations can be removed: real `SizeRw`, the `Entrypoint`/`Cmd` split, the missing filters, and `RepoDigests`. The missing `bridge` network stays. Details and order: "Removing the E2 deviations" in `docs/design/engine-api.md`; PLAN has the item. I suggested starting with `SizeRw` and the split.

- **Engine API E3 (next when asked).** Changes without streams: container create, start, stop, restart, kill, pause, unpause, wait, rename, update and delete, prunes, image tag and delete, network and volume create, delete, connect and disconnect, starting with failing tests that run `docker run -d`, `stop`, `rm` and friends against the disposable runtime fixture from `lifecycle.rs`. Then E4 to E6 (`docs/design/engine-api.md`).

- **Next: phase 4, macOS.**
  - `bocker machine` (start, stop, status, rm, resources);
  - Virtualization.framework with the guest's kernel, initramfs and a data disk;
  - downloading the guest image and verifying it against checksums pinned per Bocker version;
  - virtiofs share of the home directory at the same path (`BOCKER_SHARES` identity mapping);
  - vsock to the agent, and the published-port forwarder;
  - signing with `com.apple.security.virtualization`.
  - The client code in `src/bridge/` (protocol, paths, client) is portable, but the crate as a whole doesn't build for macOS yet. Splitting the client out (or gating Linux-only modules) is the first task.
  - End-to-end checks need the user's Mac.
- **Phase 5, Windows.** `wsl --import bocker` from `rootfs.tar.gz`, `wsl.conf` boot, and `C:\` → `/mnt/c` shares (`paths.rs` already handles drive paths). The guest's busybox `/init` path is for VMs; WSL boots its own init, so it needs a WSL boot command.
- **Publishing.** Neither the guest images nor the npm packages are published. Guest images need the GPL sources of their Alpine packages published alongside (THIRD_PARTY.md).
- **User to-dos:**
  - run `shared_namespace.sh` on a Linux machine (see PLAN);
  - run containers with the arm64 build on arm64 hardware;
  - phase 4 checks on a Mac.
- **Breaking changes to call out on release:**
  - `inspect` returns an array;
  - `ps` columns changed;
  - privileged containers are refused on user-defined networks;
  - networked containers share one user namespace and need `uidmap`;
  - outbound access needs `nft` and carries no ICMP;
  - the build script was renamed;
  - the main npm package has no binaries;
  - `BOCKER_HOST` now makes `bocker` a client.
- **Gaps:** SCTP, volume drivers, `ps`/`inspect` formats, image file ownership, stricter capability defaults, and the macOS/Windows VM.
