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
- **Engine API, slices E1 to E5.** The user asked for the Engine API server in the plan with Red/Green TDD, then for E2, E3, E4 and E5. Plan: `docs/design/engine-api.md` (slices E1 to E6) and the PLAN item.
  - **E1 (`7842131`)**: the service, `/_ping`, `/version`, `/info`, version prefixes and errors. **E2 (`76d1023`)**: read-only images, containers, networks, volumes and `/system/df` (`src/engine_api/read.rs`, container documents in `src/containers/engine.rs`). **Removed deviations (`31db183`, `3771fa9`, `c6f611f`)**: real `SizeRw`, split `Entrypoint`/`Cmd`, Docker's filters, `RepoDigests`. **E3 (`d5cd0b6`)**: changes in `src/engine_api/write.rs`, with create parsed by the CLI's clap `Create` and prunes shared with the CLI.
  - **E4 (this session, Red/Green for each part):**
    - `ee86dea`: tiny_http replaced in the Engine API by `src/engine_api/http.rs` (one request per connection, chunked streams, hijack with 101). `Outcome::{Reply, Stream, Hijack}` in `engine_api.rs`. `src/engine_api/stream.rs`: `logs` (frames, `tail`, `follow`), `attach` (follows the current execution or the next; `logs=1` replay; input to the execution FIFO), streamed `wait` with `next-exit` and `removed`. `write.rs`: `AutoRemove` (400 with a restart policy), `StdinOnce` marker, `resize`. Store helpers in `containers/execution.rs`: `current_run` (errors once the bundle is gone), `run_input`, `close_run_input`, `set_stdin_once`, `set_remove_on_exit`, `resize_terminal`, `record_removed_exit`/`removed_exit` (`<store>/exits/<id>`, ten minutes), `finish_removal` (called by `start_with` after it drops the lock). StdinOnce: the FIFO's read end is the workload's stdin and the monitor holds the only lasting writer on fd 3 (`BOCKER_STDIN_KEEPER`), dropped when `stdin-closed` appears in the execution. `terminal::forward_from` takes any reader.
    - `23575c6`: `src/engine_api/exec.rs`: exec create, start (pipes, or `openpty` with `setsid`/`TIOCSCTTY` for `Tty`; `Detach`), inspect, resize, in an in-memory map. `Store::exec_command` with `ExecSpec` (args, tty, user, env, workdir) now also serves `bocker exec`.
    - `089a309`: `POST /images/create` in `write.rs` via `registry::pull_image` (returns name, digest, ID); loopback registries are insecure; 404 for a missing manifest; `fromSrc` 400.
    - `f0b7873`: `src/engine_api/events.rs`: snapshot diffs every 100 ms; container and image events; `type`, `event`, `container`, `image`, `label` filters; `until`.
  - **After E4 (this session, the user approved the recommendation):** `b5fa54e` applies detach keys to any attached input (`send_input` always uses `forward_from`) and adds `docker import` through `images/create?fromSrc` (`image::import_from` takes a reader; `Query::get_all` for repeated `changes`). `eceffc4` moves pulls to `src/engine_api/pull.rs`: the pull runs on a thread with a progress callback (`registry::pull_image_with`, `PullEvent`), the handler waits for the first message so early failures keep an HTTP status (404, 401), then streams Docker's per-layer lines; `X-Registry-Auth` username and password replace saved logins. `docs/design/engine-api-events.md` designs the event log and saved exec sessions.
  - **Event log slice 1 and `bocker events` (`ad40791`; the user said yes to the design note's open question about `bocker events`, Red/Green).** `src/events.rs`: `Store::record_event` appends one Docker event per line to `<store>/events.jsonl` (one `O_APPEND` write, lines under 4000 bytes), rotating to `events.1.jsonl` past 1 MiB under its own `events.lock`; `read(root, Window, emit)` replays history when `since` or `until` is given (Docker's rule), then follows, reopening after a rotation. Callers: `Store::container_event`/`container_event_for` in `containers.rs` (create, update, pause, unpause, kill in `signal()`, `stop` via `stop_recorded`, restart, destroy), `identity.rs` (rename with `oldName`), `execution.rs` (start in `launch`, die where the exit code is written); images by diffing the index in `save_index` (tag, untag, delete) and `image_added` (import, load, pull). `stop_recorded` waits up to 2 s for the exit code so `stop` follows `die`. The snapshot poller is gone. `engine_api/events.rs` now only parses the query and streams `read`. CLI: `Action::Events` and `SystemAction::Events` (`--since`/`--until` as timestamps, RFC 3339, dates or durations; `--filter`; `--format json` or a Go template; Docker's default line in UTC). `image_config::signal_number` gives Docker's numeric `signal` attribute.
  - **E5 (this session, Red/Green):**
    - `46ea607` (E5a): `http.rs` reads only the head; `Body<R>` decodes `Content-Length` or chunked framing; `read_body` caps in-memory bodies at 16 MiB (413, after draining the rest). `streams_body` in `engine_api.rs` (`/build`, `/images/load`, `/images/create`) hands the handler an `http::Body` via `Request::take_body`. New `src/engine_api/images.rs`: `images/get` and `images/{name}/get` (via `archive::write_docker_archive`), `images/load` (Docker's `Loaded image` lines), `images/create?fromSrc` (moved from `write.rs`).
    - `df8cd41` (E5b): `src/engine_api/push.rs`: `/auth` via `registry::try_login` (`LoginRefused` gives 401; nothing saved, as in Docker) and `images/{name}/push` streaming Docker's lines from `registry::push_image_with` (`PushEvent`), with `X-Registry-Auth` and insecure loopback registries.
    - `d12a4a9` (E5c): classic `POST /build` in `images.rs` (context unpacked into a temp dir in the store; `builder::build_with` reports `Step N/M` lines; extra `t`s tagged; needs `t`; 400 for `buildargs`, `labels`, `target`) and `POST /commit` in `write.rs` (`CommitArgs` through the CLI's clap `Commit`).
    - `55cee75` (E5d): Compose v2 smoke tests, without networks and on the project's default network. The stand-in runtime now joins the holder's namespaces through Python's `os.setns`. Running the whole suite then exposed resets when `/build` refused a request without reading its body; `http::Body` now drains itself on drop (test `refuses_streamed_bodies_without_resetting` failed first). The no-network Compose test passed on its first run with no code change; it was not Red first.
  - **After E5 (the user approved steps 1 and 2 of the recommendation, Red/Green; BuildKit waits for a check):** `9bba77b` pushes every local tag when the API push names none (`docker push --all-tags`; plain `docker push NAME` sends `latest`, so the E5 row overstated the gap). `db7e542`: `src/substitution.rs` (`expand(text, lookup, Words::{Shell, Json, Raw})`, escaping each value for the next parser) and `ARG` in `builder.rs` (globals for `FROM` and re-declaring stages, `Stage::args`, `Stage::variable` with ENV over ARG, `Stage::run_env` adding declared and proxy arguments to `RUN` only, the unused-argument warning), `--build-arg`, `buildargs` in `/build`. `011620e`: `Build.tag` is a `Vec` (none means untagged; `build_with` returns the ID and tags every name itself), `--target` (cuts the instruction list after the stage), `--label`, `ADD` (`is_archive`, `unpack_into`, `add_url` over `image::http_get`), and `q` in `/build`.
  - **Builder gaps (this session; the user asked for them before the BuildKit check, Red/Green):** `9bc0bab` adds the `#`, `##`, `%`, `%%`, `/`, `//` forms to `substitution.rs` (`glob`, `trim`, `replace`). `063dd4e`: `copy_options` (`--from`, `--chown` via `containers::users::resolve`, octal `--chmod`, `--link` accepted), and an `Owners` map per stage (`layer_owners` from base layers, set by `--chown`) that `snapshot` writes into the layer headers (root otherwise). `8d97c2d`: `ONBUILD` stores triggers in `config.OnBuild`; `build_with` now runs a queue, and `FROM` returns the base's triggers, which are queued ahead without a step number (`# Executing N build triggers`). `2f996a3`: `src/builder/run.rs` takes `RUN` (options `--mount`, `--network`, `--security`; mounts appended to the spec; stub mount points removed after the step) and `bocker build --secret`/`--ssh`; blank tar uid/gid fields read as 0 (standalone caught it). Then `0ecb487`: `src/build_cache.rs` (record and lock per cache; `open`, `list`, `prune`, `Filters`), `bocker builder prune`, `BuildCache` in `/system/df` and `POST /build/prune` in `write.rs`. New suite `build_mounts` (Cargo.toml) with a Python stand-in runtime that does `unshare -Urm`, real bind/tmpfs mounts and `chroot` into an image holding the host's `/bin/sh` and its libraries.
  - **Deviations.** The E5 row is now "Engine API builds": only BuildKit (`DOCKER_BUILDKIT=0`), and secret and SSH mounts, which `/build` can't receive. New rows under "Images, builds and registries": "`RUN --mount` in the classic builder" (Bocker takes it everywhere) and "Cache mounts" (`uid`/`gid` ignored; `builder prune` removes every unused cache with or without `--all`; `docker builder prune` needs `DOCKER_BUILDKIT=0`); "Build layers" notes `COPY --link`. Call these out in the PR. The request-body gap is closed. DOCKER_DEVIATION rows: "Engine API server", "Engine API changes" (now only create's ignored fields, `Entrypoint` split, `default` network, limited `update`), "Engine API streams" (now only: no network, volume or exec events, exec in memory with null `ExecIDs`, identity tokens ignored, `bocker events` times in UTC) and "Engine API objects". Call out "Engine API streams" and the shrunk "changes" row in the PR.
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

- **BuildKit npm packages (this session; the user chose npm over GitHub downloads, so it works where `github.com` is blocked, a separate package installed on request, and no runc).** New `tests/packages/bocker/buildkit_packages.cjs` (10 tests) and the changed `guest_image.py` tests failed first. Added `scripts/buildkit.pins` (BuildKit v0.35.2 and RootlessKit v2.3.6, digests for both architectures and both licences), `scripts/fetch-buildkit.sh x64|arm64` (checks every download, writes `native/buildkit-linux-<arch>/`) and `scripts/stage-buildkit-package.cjs main|linux-x64|linux-arm64` (writes `npm/buildkit/` and `npm/buildkit-linux-<arch>/`). The guest build takes BuildKit from `native/buildkit-linux-<arch>/`; Alpine's `rootlesskit` and its three libraries left `guest/packages` and both locks (removed by hand, nothing else changed). Real downloads for both architectures passed their digests; packed sizes 46 MB (x64) and 43 MB (arm64); `npm install --global` of the main BuildKit tarball with the x64 one worked from local files, and `buildkitd --version` and `rootlesskit --version` ran. Node tests 35; guest tests 15 with both architectures built and booted (BuildKit builds with upstream RootlessKit pass).
- **youki as BuildKit's worker (this session; the user approved shipping BuildKit as a remote builder, step 1 first, Red/Green).** `guest_image.py` failed first (BuildKit pins, the `rootlesskit` package, image contents, the two BuildKit self-test lines, then the youki and BuildKit licences). `scripts/build-guest.sh` pins BuildKit v0.35.2 (`buildkit_amd64`, `buildkit_arm64`, `buildkit_license`; `BOCKER_BUILDKIT_ARCHIVE` and `BOCKER_BUILDKIT_LICENSE` for local copies) and installs `buildkitd`, `buildctl` and both licences; `guest/packages` adds `rootlesskit`; `guest/selftest` starts rootless `buildkitd` with `--oci-worker=true --oci-worker-binary=/usr/local/bin/youki` and builds twice (Docker archive into `bocker load` and `bocker run`, and a local export). Now 15 fast tests and the 4 built-image tests pass on x64 and arm64 (about a minute per boot on x64 and two on arm64 without KVM). Both locks were refreshed with `--update-lock`: Alpine had replaced `linux-virt` 6.12.121 with 6.12.122, and `rootlesskit` adds `iproute2-minimal`, `libcap2` and `libelf`. Notes in `docs/design/buildkit.md`.
- **BuildKit check (no code change).** Findings and options in `docs/design/buildkit.md`. Tried by hand as `tester`, with BuildKit v0.35.2, RootlessKit v2.3.6 and youki v0.8.0 downloaded into `/home/tester` (not in the repository) and `uidmap` installed: rootless `buildkitd` with runc builds busybox `RUN` steps; a buildx remote builder with `default-load=true` makes plain `docker build` and `docker compose build` load into Bocker; a `/grpc` byte pipe gets as far as `exporter "moby" could not be found`. youki as the worker fails on cgroup v1. Recommendation C awaits the user's go-ahead (PLAN).
- **After `builder prune`.** Both new tests failed first (`builder prune` was an unknown command; `/system/df` had an empty `BuildCache`). Then: build_mounts 3, engine_api 50 (the new test runs `docker system df` and `docker system prune` through the service), every other suite as below, unit tests 69, clippy the same 6. By hand: `docker builder prune` fails with "driver not running" (buildx) and works with `DOCKER_BUILDKIT=0`.
- **After the builder gaps.** New tests failed first: the substitution unit test, `copy_options_set_owners_and_modes_in_the_layer` and `onbuild_triggers_run_in_the_child_build` (features), and both `build_mounts` tests. Unit tests: 69. Suites: build_mounts 2, engine_api 49, features 41, standalone 31 (MSRV as root), container_files 10, lifecycle 73, network_holder 9, container_networks 15, local_registry 12, oci_archive 3, registry_push 10, bridge 7. Clippy: the same 6 warnings. Next (agreed earlier): the BuildKit check in PLAN.
- **After the builder work.** New tests failed first: `build_args_and_variables_follow_docker` and `build_options_and_add_follow_docker` (features), `builds_with_build_arguments` and `builds_with_labels_targets_and_no_tag` (engine_api; the second also caught `docker build -q`), and the all-tags check in `logs_in_and_pushes_images`. Unit tests: 68 (3 for substitution). Suites: engine_api 49, features 39, standalone 31 (MSRV as root), container_files 10, lifecycle 73, network_holder 9, container_networks 15, local_registry 12, oci_archive 3, registry_push 10, bridge 7. Clippy: the same 6 warnings.
- **After E5.** `engine_api.rs`: 47 tests, passing in two full runs after the last change. The E5 tests failed first, except `compose_runs_a_project_without_networks`, which passed on its first run. They cover save and load; streamed bodies (17 MiB JSON gives 413, a 20 MiB layer image round trip, a chunked import); login and push; build and commit; both Compose smoke tests; and `refuses_streamed_bodies_without_resetting`. The real `docker` CLI 29.9.3 (buildx v0.39.0, compose v5.7.1) ran `save`, `load`, `login`, `push`, `DOCKER_BUILDKIT=0 docker build`, `commit` and `compose up -d`/`ps`/`logs`/`down`. Unit tests: 65. Every other suite passes: standalone 31 (MSRV as root), container_files 10, features 37, lifecycle 73, network_holder 9, container_networks 15, local_registry 12, oci_archive 3, registry_push 10, bridge 7. Clippy: nothing new (the same 6 warnings).
- **After the event log and `bocker events`.** `engine_api.rs`: 39 tests, three runs in a row; the 3 new ones (`events_keep_a_history`, `events_record_container_controls`, `bocker_events_reads_the_same_history`) failed first, and `streams_events` now passes `since` (Docker replays history for `until` alone). The controls test then caught `stop` before `die`, fixed with `stop_recorded`. Unit tests: 64 (the log's writer, rotation, window, follow, time parsing and line format tests came with the module). Every other suite passes: standalone 31 (MSRV as root), container_files 10, features 37, lifecycle 73, network_holder 9, container_networks 15, local_registry 12, oci_archive 3, registry_push 10, bridge 7. Clippy: nothing new.
- **After the E4 deviation fixes.** `engine_api.rs`: 36 tests, three runs in a row; the 3 new ones (detach keys without a terminal, import, layer progress and the client's login, each with the Docker CLI) failed first, and the pull test's `fromSrc` 400 now checks an unsupported scheme. Unit tests: 58. local_registry 12, registry_push 10 and features 37 pass after the changes.
- **Engine API.** `engine_api.rs`: 33 tests, passing three runs in a row after each E4 part. The 9 E4 tests (logs; attach and waits; AutoRemove; resize; the `docker` CLI in the foreground; exec; `docker exec`; pull; events) all failed first. The real `docker` CLI 29.9.3 runs `logs -f --tail`, `run` in the foreground, `start -a`, `run -i --rm` with piped input, `exec` (with `-e` and `-i`), `pull`, `run` pulling a missing image and `events --until --filter` against the service. The fake runtime runs `/bin/sh` processes on the host (for `run` and `exec`), changing to `cwd`. The binary's unit tests: 55. Clippy adds nothing new (three collapsible-`if` warnings in untouched files come from a newer clippy). After E4 every Rust suite in the table below was rerun and passes, with the same counts.

- **Guest image.** `BOCKER_GUEST_BUILD="x64 arm64" python3 tests/packages/bocker/guest_image.py`: all pass (15 fast and 4 built-image tests). The fast tests failed first.
  - Both architectures boot twice under QEMU without KVM; with the BuildKit builds, a boot takes about a minute on x64 and two on arm64.
  - Rootless `buildkitd` with youki as its worker builds a Dockerfile `RUN` step, and Bocker loads and runs the result.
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

- **Event log slices 2 and 3 (next if the user agrees).** Network and volume events, then saved exec sessions with an exec monitor, in `docs/design/engine-api-events.md`. Slice 1 and `bocker events` are done.
- **Ship BuildKit as a remote builder (in progress, approved).** Step 1 (youki as the worker on cgroup v2, in the guest image) and step 2 (the optional `@sugatoray-ai/bocker-buildkit` npm packages, which the guest build also uses) are done. Next with Red/Green: find the installed package from Bocker (`BOCKER_BUILDKITD` override, install hint when missing), start and supervise it rootless from `bocker system service` or a `bocker buildkit` command, register the buildx remote builder (`default-load=true`, with E6's Docker context), then drop `DOCKER_BUILDKIT=0` from the docs and the deviation register. Linux hosts with cgroup v1 are out of scope (no runc, agreed with the user); PLAN has a ticket to detect them and say so. Nothing is published to npm yet.
- **Engine API E6 (when asked).** The API through the macOS and Windows VM, `docker context`, on-demand start, TLS. Untested with the real CLI: `run -it`/`exec -it` (the test host has no terminal for the CLI); the API's terminal paths are tested with raw HTTP.
- **Lifecycle test leak (pre-existing).** The lifecycle suite leaves `bocker internal-monitor attached` processes (and their stand-in runtime) behind after the temporary store is gone, the same before and after E4. Kill them after test runs; worth a fix.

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
