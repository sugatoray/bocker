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
- **Engine API, slices E1 to E3.** The user asked for the Engine API server in the plan with Red/Green TDD, then for E2, then E3.
  - **Plan.** `docs/design/engine-api.md` plans slices E1 to E6, and PLAN has the item.
  - **E1 (commit `7842131`).** `src/engine_api.rs` adds `bocker system service [-H unix:///PATH]`: tiny_http on a 0600 Unix socket, default `$XDG_RUNTIME_DIR/bocker/docker.sock`. It serves `/_ping`, `/version` and `/info`, reports API 1.47, accepts 1.24 and later, and returns Docker's error messages. `main.rs` gained `#![recursion_limit = "256"]` for the large `json!` in `info`.
  - **E2 (commit `76d1023`).** Read-only `GET /images/json`, `/images/{name}/json` and `/history`, `/containers/json` (`all` and filters), `/containers/{id}/json`, `/networks`, `/networks/{id}`, `/volumes`, `/volumes/{name}` and `/system/df`, with Docker's 404 messages and 400 `invalid filter '<key>'`.
    - `src/engine_api/read.rs` has the handlers, `Query` and filter parsing; `ApiError` in `engine_api.rs` carries the HTTP status.
    - `src/containers/engine.rs` builds container summaries and inspect documents and owns the `ps` status text, which `ps` now calls.
    - `image_list::select` reuses the CLI's image filters for `/images/json` and `/system/df`.
  - **Removed deviations (commits `31db183`, `3771fa9`, `c6f611f`).** The user approved removing four of the five E2 deviations:
    - `/system/df` `SizeRw` is the container's own changes (`writable_size`, as `bocker diff`), and `SizeRootFs` adds the image;
    - container documents split `Config.Entrypoint` from `Config.Cmd` (from `entrypoint_override` or the image) and show `Config.ExposedPorts` (a new `exposed_ports` record field, with an image fallback for old records);
    - Docker's list filters, with container `name` as a regex (new `regex` dependency), image `until` (also in `bocker images`) and network `dangling`;
    - `pull` and `push` save `repository@sha256:...` in a new `digests` map in the store index, reported as `RepoDigests`.
  - **E3 (commit `d5cd0b6`).** `src/engine_api/write.rs` changes the store, calling the CLI's store code:
    - containers: `POST /containers/create` (Docker's body → `bocker create` arguments, parsed by the CLI's clap `Create` through a `no_binary_name` wrapper), `start`, `stop`, `restart`, `kill`, `pause`, `unpause`, `wait` (`not-running` only), `rename`, `update` (resources and restart policy, also through clap), `DELETE` and `prune`;
    - images: `POST /images/{name}/tag`, `DELETE /images/{name}` with Docker's in-use and multiple-repository checks, `prune` (with `dangling`);
    - networks: `create`, `connect`, `disconnect`, `DELETE`, `prune`; volumes: `create`, `DELETE`, `prune` (anonymous only unless `all`).
    - Statuses as Docker: 201, 204, 304 (start running, stop stopped), 403 (network removal and endpoint errors), 404, 409 (name conflicts, state conflicts, removing running containers or used images).
    - Shared with the CLI: `prune_containers_matching`, `image_prune::prune_images`, `prune_networks`, `prune_volumes`, and `Index::remove_reference` (reports untagged tags and the deleted ID). Container documents gained `HostConfig` limits (`Memory`, CPU, `PidsLimit`, `ReadonlyRootfs`).
    - `route` now reads the request body and handlers return a `Reply`.
  - **Deviations.** DOCKER_DEVIATION has "Engine API server" (E1), "Engine API changes" (E3: create ignores fields without a Bocker flag, multi-word `Entrypoint` split, `default` network is `none`, `AutoRemove` 400 and `wait` conditions until E4, `update` limited to resources and restart policy) and "Engine API objects", now only: no `bridge` network, `NetworkMode` default `none`, `ancestor` by layer extension, `RepoDigests` only for images pulled or pushed by this release, `isolation`/`is-task` matching everything. Call all three out in the PR.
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

- **Engine API.** `engine_api.rs`: 24 tests. The 8 new E3 tests (create and control containers, wait and prune filters, the `docker` CLI on containers, image tag/remove/prune, the `docker` CLI on images, networks, volumes, the `docker` CLI on networks and volumes) all failed first with 404 "page not found" and pass now, three runs in a row. The real `docker` CLI 29.9.3 runs `run -d`, `create`, `pause`, `stop`, `start`, `restart`, `kill`, `update`, `rename`, `rm -f`, `container prune`, `wait`, `tag`, `rmi`, `image prune -af`, `network create/connect/disconnect/rm/prune` and `volume create/rm/prune -af` against the service. The fake runtime gained `pause`, `resume` and `update`. After E3 every Rust suite below was rerun and passes; the binary's 49 unit tests pass; clippy adds nothing new.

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

- **CLI catch-up (not started).** The CLI lags the API: `bocker ps` has no `--filter` (the matching in `src/containers/engine.rs` could serve it), `bocker images --digests` and `bocker image inspect` don't show the registry digests now kept in the store index, and `bocker rmi` lacks the in-use check that `DELETE /images` has. PLAN has the ticket.

- **Engine API E4 (next when asked).** Streams: `images/create` pull progress as JSON lines, `containers/{id}/logs` with Docker's multiplexed frames and `follow`, `attach` and `exec` with connection hijacking (tiny_http `Request::upgrade`), `exec/{id}/start`, `resize`, `/events`; then `AutoRemove` and the `next-exit` and `removed` wait conditions, so `docker run --rm` and `docker run` without `-d` work. Then E5 and E6 (`docs/design/engine-api.md`).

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
