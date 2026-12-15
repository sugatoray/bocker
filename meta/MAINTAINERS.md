# Bocker experiment maintainer guide

## Layout

- [`src/packages/bocker/`](../src/packages/bocker/) contains the Rust CLI, npm wrapper for `@sugatoray-ai/bocker`, and native build scripts. `bin/platform.cjs` decides which native package serves a machine; `scripts/stage-platform-package.cjs` writes each per-platform package into the ignored `npm/` directory. `src/engine_api.rs` is the Docker Engine API server (`bocker system service`). `src/bridge/` is the command bridge: `bocker guest-agent` and the `BOCKER_HOST` client. `guest/` holds the files and Alpine package locks for the guest image that macOS and Windows will run in a VM, built by `scripts/build-guest.sh` into the ignored `dist/guest/`. The design for macOS and Windows is in [`docs/design/desktop-platforms.md`](../docs/design/desktop-platforms.md).
- [`tests/packages/bocker/`](../tests/packages/bocker/) mirrors the package path. Cargo discovers the Rust integration tests through explicit targets in the package manifest. The Linux runtime checks are shell scripts in the same directory.
- [Experiment Scrolls](../docs/.scrolls/STARTER.md) explain how to update the handoff, gap notes, and backlog. Record user-facing changes in the [experiment changelog](../CHANGELOG.md).

## Docker compatibility and tests

[Feature dashboard](../docs/feature-dashboard.html) is a standalone snapshot. Run `python scripts/refresh_dashboard.py` from the experiment after editing the checklist, feature inventory or gap analysis. Review the “Up next” copy and the area and title of new checklist items in the inline JSON. Run `python tests/feature_dashboard.py` and commit the refreshed HTML. The percentage counts checked tasks equally. The inventory includes features outside the checklist.

Use the [Docker CLI comparison](../docs/docker-cli-parity.md) to identify behavior to match and the [prioritized checklist](../docs/.scrolls/PLAN.md) to track implementation. For each change, add a failing regression test, implement the behavior, and verify the full suite. When matching a Docker command, check its arguments, stdout and stderr, and exit status.

Keep [`FEATURES.md`](FEATURES.md) current. Update the inventory when a feature is added, changed, or removed, and record the supported options and limitations. Track planned work in the prioritized checklist.

Keep [`DOCKER_DEVIATION.md`](DOCKER_DEVIATION.md) current. It lists every place where a supported feature behaves differently from Docker, with the reason and any way to get Docker's behavior. Update it in the same change that adds, alters or removes a deviation, and call the deviation out in the pull request. Missing features belong in the parity table and gap analysis instead.

From the experiment directory, run:

```sh
cargo fmt --all --manifest-path src/packages/bocker/Cargo.toml --check
cargo test --locked --manifest-path src/packages/bocker/Cargo.toml
```

Registry and URL import tests use loopback HTTP fixtures. The `Routes` fixture in `features.rs` answers fixed request targets and records them; search and platform tests use it for the v1 search API, catalog pagination and image indexes. Run the shell checks separately on a Linux host or guest that permits rootless namespace mounts, using a Docker archive of `alpine:3.22` as the fixture. The runtime check imports a root filesystem tar and runs its configured default command and environment by short ID. See the [package build and test instructions](../src/packages/bocker/README.md#build-and-test).

`tests/packages/bocker/lifecycle.rs` uses a disposable runtime fixture for command ordering, lock behavior, environment files, labels and filtered pruning. Run pruning checks in a disposable `BOCKER_HOME`. Keep the fixture on the same filesystem as the test binary so parallel tests can hard-link it. `runtime.sh` exercises the same restart command with the bundled runtime.

Run `tests/packages/bocker/identity.sh` with the binary and Alpine archive to check live rename, name reuse and container IDs across lifecycle, file and runtime commands.

`tests/packages/bocker/bridge.rs` runs `bocker guest-agent` on a Unix socket and the client through `BOCKER_HOST`. Its hidden `--exec` option makes the agent run `/bin/sh` in place of Bocker, so the tests can check terminals, resizes, signals, input and the environment without containers.

`tests/packages/bocker/engine_api.rs` tests `bocker system service` over its socket with raw HTTP, and with the real `docker` CLI when one is on `PATH` (or named by `BOCKER_TEST_DOCKER`). No Docker daemon is involved. Each Engine API slice in `docs/design/engine-api.md` starts with failing tests there. The Ubuntu `docker.io` package provides the CLI and the Compose plugin.

`tests/packages/bocker/guest_image.py` checks the guest image. Its fast tests need no network. With `BOCKER_GUEST_BUILD="x64 arm64"` it also builds both images from `native/` (so run `scripts/build-linux.sh` first, after any Rust change) and boots each one twice under QEMU (`apt-get install qemu-system-x86 qemu-system-arm`). The guest self-test runs a rootless container, checks a memory limit and calls the bridge over vsock. Without KVM each boot takes about 10 seconds on x86-64 and 40 on arm64. `BOCKER_GUEST_OUT` reuses an existing `dist/guest`. Refresh the Alpine pins with `scripts/build-guest.sh --update-lock x64` and `arm64` when Alpine removes a pinned version from its mirror; the build fails until then.

Use `tests/packages/bocker/top.sh` with the same arguments to verify a shell and its child using default and custom process columns.

Run `tests/packages/bocker/batch.sh` to verify partial failures, batch start and stop, and forced removal in a rootless guest.

Run `tests/packages/bocker/stop_signal.sh` to check the exit status of a workload with a custom stop signal.
Run `tests/packages/bocker/stats.sh` to verify running and stopped thread counts. Keep shared host counters out of the results.
Use `tests/packages/bocker/attach.sh` to test interactive stdin against the bundled runtime. Keep each input FIFO private to its own execution.
Run `tests/packages/bocker/tty.sh` in the Linux guest to check that stdin and stdout are terminals after run, start and restart. Test input and exit status on each execution.
Use `tests/packages/bocker/detach.sh` for two disconnects and a final read from the same shell. The lifecycle suite checks restoration of the client terminal and key sequences split across reads.
For a real terminal comparison, run `python tests/packages/bocker/terminal_reference.py docker` and repeat with `bocker` on a supported host. Both engines need a local Alpine 3.22 image.
Keep the short-lived workload test in `lifecycle.rs` synchronized with the status poll so the launch race stays reproducible.
The `splitter` and `resizer` fixture workloads in `lifecycle.rs` cover separate output streams and terminal resizing. `resizer` adopts a test-owned pseudoterminal named by `BOCKER_TEST_PTS` as its stdin, so the test can read the window size the client applied. Tests that inject stored output append multiplexed frames to `output.frames`. The fixture's `exec` copies the process file to `runtime/<name>/probe.json` and exits with the code in `<store>/<name>.probe-exit` (sleeping when `<name>.probe-sleep` exists), so health tests can steer probes before the container starts. The monitor never passes `--detach` to the runtime, so `attached` keeps running and `exits` exits 37 under it, which suits the restart and health tests. The fixture's `update` copies the `-r` resources file to `runtime/<name>/resources.json`. Spec-level checks for limits and security options create containers in `features.rs` and read `containers/<name>/config.json`, which needs no runtime. User tests in `features.rs` use the `Users` fixture: images with passwd and group files, `BOCKER_SUBUID_FILE` and `BOCKER_SUBGID_FILE` pointing at test ranges, and a `PATH` holding stub `newuidmap` and `newgidmap`, so they never depend on the host's `/etc/subuid`. The foreground detach tests capture client output in files, because a client that fails to detach leaves the fixture runtime holding its pipes.
Run `node --test tests/packages/bocker/attach_launcher.cjs` for direct-PID signals and the older Node fallback. Run `node --test tests/packages/bocker/platform_packages.cjs` for the per-platform packages: it lays out fake `node_modules` trees, and overrides `process.platform` and `process.arch` to check the launcher's lookup order and its messages for macOS, Windows, a missing Linux package and an unknown platform. It also covers the prepack check, staging (packed with `npm pack --dry-run`), and the build script's argument check. `BOCKER_PACKAGE_ROOT` points the scripts at a test directory.
Volume and mount tests in `features.rs` read `volumes/<name>/volume.json` and `_data` and the container's `config.json`, with no runtime. Compose volume and `run --rm` cleanup tests run in `lifecycle.rs`, because they need `compose up` and an attached run to finish; `run --rm` uses the `exits` workload so the container exits on its own.
`inspect` prints an array, so tests read `[0]` of it. Lifecycle tests read `ps` through `ps_rows`/`ps_row`, which slice each line at the header's column offsets; match STATUS by prefix or suffix (`Up `, `Exited (37) `, `(Paused)`), since durations vary. Each execution records `started-at`; the exit time is the `exit-code` file's modification time. Network tests in `features.rs` read `network inspect` and the container record's `networks` map from `inspect`, with no runtime. Compose network tests run in `lifecycle.rs`. Until shared namespaces exist, a member's `config.json` keeps its own network namespace; assert that, and change the assertion when the shared-namespace slice lands. Network records live in `networks/<name>.json` and change only under the store lock; container membership is computed from container records, so a removed container leaves no stale endpoint.

`tests/packages/bocker/network_holder.rs` drives the network holder through the hidden `internal-network-request` command and enters endpoint namespaces with `nsenter --preserve-credentials` and `python3`. Without `newuidmap`, the holder maps only the invoking user and denies `setgroups`, so plain `nsenter` fails there. The suite needs unprivileged user and network namespaces but no runtime, and it runs on the Cloud host. `BOCKER_NETWORK_HOLDER_IDLE_MS` shortens the idle exit for tests. Each test's `Cleanup` guard kills its holder, so a failed test leaves no process behind; check with `pgrep -fa internal-network-holder`. The suite also covers `started` (a member is detached when its workload exits, watched by pidfd) and the in-place `connect` and `disconnect` requests, using a `python3` server as the workload. Netlink message layouts, link plans, the generated `resolv.conf` and `hosts` text and the holder's detached start have unit tests in `src/networks/`. `tests/packages/bocker/container_networks.rs` runs whole containers on networks with a Python fake runtime that joins the namespaces a spec names by path with `os.setns` before exec (Python 3.12 or later), as youki should, so the PID it reports is already a member, and runs the command on the host filesystem. Commands use absolute paths such as `/usr/bin/python3`. It checks connectivity, isolation, names through `127.0.0.11`, hot-plug, re-attach after a holder crash, published ports, Compose service names and slice B3's outbound TCP: a member reaches a test server on the host's non-loopback address, an `--internal` member gets "unreachable", and the way out never reaches another network. The same holds for UDP against a host echo server, and an idle UDP flow closes. The suite's `Fixture::command` sets `BOCKER_UDP_FLOW_IDLE_MS=2000` for the holders it starts. The UDP relay needs `tproxy` and `IP_TRANSPARENT` in the holder's user namespace. The holder also turns off `br_netfilter` in its own namespace; with it on, every datagram ends as "no port". `status` reports `udp_flows`. The outbound tests need `nft`, found on `PATH` or in `/usr/sbin`, `/sbin`, `/usr/bin` or `/bin` (the tests run Bocker with a `PATH` that has no `sbin`). The holder's `status` reply lists each member's `dns` servers, and has `"outbound": false` when nftables setup failed; the reason is in `<store>/network/holder.log`. Its `Drop` kills workloads and the holder. The `lifecycle` fake runtime also runs a short-lived process inside joined namespaces, because the holder refuses a `started` PID outside the member's namespace. `BOCKER_DNS_UPSTREAM=IP:PORT[,...]` points forwarding at a test server, and an `attach` request's `dns` list (`IP` or `IP:PORT`) at a member's own. `BOCKER_HOST_GATEWAY_IP` fixes what `--add-host NAME:host-gateway` maps to in tests. The `lifecycle` suite checks the generated `resolv.conf` and `hosts` for `--dns`, `--dns-search`, `--dns-option` and `--add-host` on a network, isolated and with host networking, and from Compose. The `features` suite checks the privileged refusal and that `network connect` and `disconnect` reach a holder that has the container attached, without starting one; the `lifecycle` suite checks the generated files and their mounts with the fake runtime. `tests/packages/bocker/shared_namespace.sh BOCKER ALPINE_ARCHIVE` must run on a Linux machine where youki works. It edits a real bundle to join the holder's namespaces and runs youki directly: once with `newuidmap`/`newgidmap` hidden, so `setgroups` is denied, and once with them. It prints one result line per case.

Port publishing rules are checked in `features.rs` from `containers/<name>/publish.json`. The relay itself joins the container's namespaces, so it cannot run here: the UDP relay and range expansion have unit tests in `ports.rs`, and the `port` lifecycle test writes `ports.json` in place of the relay.

Test grouped aliases alongside top-level commands in `lifecycle.rs`. Include missing references between valid ones for batch commands.

Run `tests/packages/bocker/pause.sh` with the binary and Alpine archive on a guest with delegated cgroup v2. It checks that a periodic writer stops and resumes, then stops a paused workload.

Run `tests/packages/bocker/prune.sh` in the same guest. It prunes containers selected by label before and after stopping a workload and verifies that a committed image still runs.

Run `tests/packages/bocker/prune_size.sh` to compare full IDs and a five-byte hard-linked file with Docker prune output.

`tests/packages/bocker/container_files.rs` checks Docker-style copy paths, symlinks, hard links, tar streams, export, and filesystem changes against the original image without starting an engine.

Run `tests/packages/bocker/snapshot.sh` with the absolute Bocker binary and an Alpine archive in the Linux guest. It checks diff output and runs images committed from live and stopped containers. Set `BOCKER_TEST_FREEZER=1` in a guest with delegated cgroup v2 to verify default pause and resume. For interoperability, load a committed image in Docker and check additions, deletions, and environment overrides.

For OCI changes, run the archive regression suite and check interoperability with Skopeo in both directions. Run the Skopeo-produced Alpine archive and the Bocker-exported archive with the same engine-free runtime harness.

Registry tests cover Basic and Bearer authentication, reuse of existing blobs, and publish ordering. They set `DOCKER_CONFIG` to a per-test directory and put fixture `docker-credential-*` scripts first on `PATH` to cover credential helpers and plaintext Docker config entries. Manifest list tests in `local_registry.rs` run against a real `bocker registry serve`: they import one image per platform from a generated tar, push them, publish a list and pull a platform back through it in a fresh store. For a registry interoperability check, use a disposable authenticated OCI Distribution registry and verify the pushed image with Skopeo and a fresh Bocker store.

The local registry tests cover uploads, persistence across restarts, dashboard data, tag deletion, and garbage collection with shared blobs, OCI indexes, interrupted uploads, and corrupt manifests. They also generate disposable certificates with the OpenSSL CLI to test HTTPS and verify that the OCI API and dashboard respect repository grants. Run `tests/packages/bocker/registry_dashboard.py` with Python Playwright and Chromium to verify the browser workflow, including read-only access and tag deletion. See the [package test commands](../src/packages/bocker/README.md#build-and-test).

## npm packaging

A release is three npm packages at one version:

- `@sugatoray-ai/bocker`, the launcher, which installs everywhere;
- `@sugatoray-ai/bocker-linux-x64` and `@sugatoray-ai/bocker-linux-arm64`, the native binaries, which the launcher names as exact-version `optionalDependencies`.

From the package directory:

1. Run `scripts/build-linux.sh x64` and `scripts/build-linux.sh arm64`. On an x86-64 host, arm64 builds through `cargo-zigbuild`; install it with `cargo install --locked cargo-zigbuild` and Zig with `pip install ziglang`. Set `BOCKER_YOUKI_ARCHIVE` when `codeload.github.com` is unreachable (see the package README).
2. Run `node scripts/stage-platform-package.cjs linux-x64` and `linux-arm64`, then `npm pack` in each `npm/<platform>/`.
3. Run `npm pack` in the package directory. The prepack check refuses an `os` or `cpu` field, and refuses platform pins that differ from the version.
4. On an x86-64 host, smoke-test the arm64 binary with `qemu-aarch64-static native/linux-arm64/bocker --version` (package `qemu-user-static`). youki fails there ("failed to seal /proc/self/exe") without binfmt; that is the emulator, not the build.
5. Install the platform tarball and the main tarball together into a temporary npm prefix, check `bocker --version` and the changed commands, and run the runtime checks with the arm64 binaries on an arm64 host.
6. Publish the platform packages before the main package, so a fresh install finds them.
7. Build the guest images with `scripts/build-guest.sh x64` and `arm64`, and boot them with `BOCKER_GUEST_BUILD="x64 arm64" python3 ../../../tests/packages/bocker/guest_image.py`. Attach each `dist/guest/linux-<arch>/` file to the GitHub release as `bocker-guest-<version>-linux-<arch>-<file>`, with its `manifest.json` and `SHA256SUMS`. Nothing downloads them yet; the macOS and Windows clients will pin these checksums.

See the [native build and license notes](../src/packages/bocker/THIRD_PARTY.md).
