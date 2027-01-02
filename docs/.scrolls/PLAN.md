# PLAN.md — Prioritized Backlog

Use the [Docker CLI comparison](../docker-cli-parity.md) as the compatibility baseline. Keep a ticket open until its behavior and error paths have regression coverage.

Marks: `[x]` is done, `[u]` is UAT pending (built, and waiting only for a user acceptance test), `[~]` is work in progress (WIP: started, with parts left to build), and `[ ]` is not started. The [feature dashboard](../feature-dashboard.html) shows them as Implemented, UAT pending, WIP and Remaining.

## Docker parity, 0.37.0 to 0.40.0

The [roadmap](../../meta/notes/cli/ROADMAP.md) has the size, files, order and rules of each item. The [parity gaps](../../meta/notes/cli/PARITY_GAPS.md) have the reason for each, and the holdouts that still wait for the user (H5, H6, H7, H12, and H10 after 0.38.0). Build none of those before the user answers. The user decided against contexts, plugins, Swarm, checkpoints, Engine API TLS, saved exec sessions and manifest lists across repositories.

- [x] Compare Docker's CLI with Bocker's by option and by behavior, and plan 0.37.0 to 0.40.0.
- [x] 37.1 (for 0.37.0): move the options of `run`, `create`, `exec`, `logs`, `pull` and `push` from `cli.rs` to files of their own, without a change in behavior. Then add the missing `container` and `image` forms, and `-v`.
- [x] 37.2 (for 0.37.0): `exec`: `-d`, `-e`, `--env-file`, `-w`, `--privileged`, `--detach-keys`. Compose and the Engine API already have most of it (`ExecSpec`).
- [x] 37.3 (for 0.37.0): `logs`: `--tail`, `--since`, `--until`, `-t`, `--details`. Save a time with each piece of output, and still read the old files. Save the output of foreground containers. The Engine API uses the same reader.
- [x] 37.4 (for 0.37.0): templates: lists as `[a b]`, real tabs and line ends in every list, one shared helper. `-f` for `network inspect` and `volume inspect`, and `[]` for an unknown name.
- [x] 37.5 (for 0.37.0): `run` and `create`: `-d --rm`, `create --rm`, `-h`/`--hostname`, `--domainname`, `--cidfile`, `--annotation`, `-q`. `HOSTNAME` in the environment, Docker's quotes in `ps`, and the refusal of `-t` without a terminal.
- [x] 37.6 (for 0.37.0): exit statuses as in Docker: 126 and 127, 1 in place of 125 outside `run`, 125 and 1 for wrong options and arguments, and 0 for `rm -f` of nothing. Check that the VM client passes them on. This can break scripts, so list it under **Changed**.
- [x] 37.7 (for 0.37.0): `run -d` and `create` print the full ID, as in Docker, not the name. A container without a name gets one of two words, such as `dreamy_saha`, also through the Engine API. This can break scripts, so list it under **Changed**.
- [x] 37.8 (for 0.37.0): several `label` filters must all match, in `ps`, `events` and the lists of the Engine API, so that `docker compose exec` finds the right container.
- [x] 38.1 (for 0.38.0): `--sysctl`, `--umask`, `--oom-score-adj`, `--ipc`, `--pid`, `--uts`, `--cgroupns`, `--cgroup-parent`, `--userns host`. Refuse what the kernel refuses without root, and say why.
- [x] 38.2 (for 0.38.0): `--device` (as a bind of the host's device), `--volumes-from`, `--volume-driver local`, `--mac-address`.
- [x] 38.3 (for 0.38.0): `--log-driver json-file`, `local` and `none`, `--log-opt max-size` and `max-file`, `-a`, `--health-start-interval`.
- [x] 38.4 (for 0.38.0): Dockerfile parser: heredocs, `# escape=`, `# syntax=` as a comment, `MAINTAINER`.
- [x] 38.5 (for 0.38.0): `COPY` and `ADD`: `--from=IMAGE`, `--exclude`, `--parents`, `ADD --checksum`.
- [x] 38.6 (for 0.38.0): `build -q`, `--pull`, `--iidfile`, `--add-host`, `--shm-size`, `--ulimit`, `-f -`, a Dockerfile or an archive from stdin, and `NAME.dockerignore`.
- [x] 38.7 (for 0.38.0): `pull -a` and `-q`, `push -a`, `-q` and `--platform`, `load -q`, `save --platform`, `image inspect --platform`, `images -a`, and Docker 29's table for `images`.
- [x] 38.8 (for 0.38.0): `network create --ip-range`, `--aux-address` and `--ipam-opt`, `connect --gw-priority`.
- [x] 38.9 (for 0.38.0): reliability: remove the container at Ctrl+C on `run --rm`, write the events in Docker's order (`kill`, `stop`, `die`), drop the caller's group for other users, and repair two tests: `detach_keys_end_attach_without_a_terminal` (`engine_api`) leaves a container and its monitor behind, and `events_follow_a_running_containers_networks` (`container_networks`) fails at random.
- [x] 38.10 (for 0.38.0): `machine stop` says when it waits for a start or a download. `machine start` refuses a macOS data folder with characters outside ASCII, and says why. Both are testable with the stand-in VM.
- [x] 38.11 (for 0.38.0): what 38.5 left out: `--chmod` with letters, `ADD` of Git repositories with `--keep-git-dir`, and `ADD --unpack`.
- [x] 38.12 (for 0.38.0): `build` skips the stages that the target doesn't need, and takes files that their owner can't read, as after `RUN chmod 000`.
- [x] 38.13 (for 0.38.0): `registry serve` over HTTP answers a TLS attempt at once, so that `docker push` and `pull` fall back to HTTP without waiting 10 seconds.
- [x] 38.14 (for 0.38.0): `/sys` in a container, and the long form of `--network`, such as `name=NET,alias=NAME,mac-address=MAC`.
- [x] 39.1 (for 0.39.0): split `compose.rs` into the file model, the command line and each command, without a change in behavior.
- [x] 39.2 (for 0.39.0): service settings for everything that `run` can do: `labels`, `hostname`, `tmpfs`, `ulimits`, `logging`, `init`, `deploy.resources` and about 30 others.
- [x] 39.3 (for 0.39.0): the long form of `volumes`; `name`, `external` and `labels` of volumes and networks; `ipam`; `secrets` and `configs` from files and variables.
- [x] 39.4 (for 0.39.0): all `build` settings that `bocker build` has, and the options of `compose build`.
- [x] 39.5 (for 0.39.0): `start`, `create`, `kill`, `rm`, `pause`, `unpause`, and the missing options of `up`, `down`, `pull` and `run`.
- [x] 39.6 (for 0.39.0): `ps` and `logs` as in Docker, with their options. `images`, `ls`, `port`, `top`, `stats`, `events`, `version`, `volumes`, `wait`.
- [x] 39.7 (for 0.39.0): `config` prints only what is set, and has Docker's options. `--project-directory`, `--progress`, `--ansi`, `--parallel`, `--dry-run`.
- [x] 39.8 (for 0.39.0): `cp`, `export`, `commit`, `attach`, `push`.
- [x] 39.9 (for 0.39.0): Compose `extends` and `include`, as in Docker's merge rules.
- [x] 39.10 (for 0.39.0): Compose scaling: `up --scale`, `scale`, the settings `scale` and `deploy.replicas`, and `--index` to choose one container. Containers get numbers, as in Docker.
- [x] 39.11 (for 0.39.0): `up --wait` and `--wait-timeout`.
- [x] 39.12 (for 0.39.0): `watch` and `up --watch`, with the setting `develop.watch`: `sync`, `rebuild`, `restart` and the actions that combine them.
- [x] 40.1 (for 0.40.0): Engine API: `/containers/{id}/stats`, and `size` in the container list, so that `docker stats` and `docker ps -s` work.
- [x] 40.2 (for 0.40.0): Engine API: `create` takes the settings that got a `run` option in 0.37.0 and 0.38.0 (`Hostname`, `Devices`, `LogConfig`, `Sysctls` and others).
- [x] 40.3 (for 0.40.0): browser interface: CPU and memory of containers, and forms to create volumes and networks.
- [x] 40.4 (for 0.40.0): browser interface: a terminal in a container, through the `exec` of the Engine API.
- [x] 40.5 (for 0.40.0): keep a whole multi-platform index under one name: `images --tree`, `save`, `load` and `push`.
- [x] 40.6 (for 0.40.0): `export`, `diff`, `commit` and `cp` read the files of other container users, in a user namespace, as `rm` does.
- [x] 40.7 (for 0.40.0): `top` takes the options of `ps` that Docker's users type: `aux`, `-o user` and others.
- [x] 40.8 (for 0.40.0): `manifest inspect -v`, `manifest annotate --os-version` and `--os-features`, `commit --no-pause`.
- [x] 40.9 (for 0.40.0): `cp` reads and writes the mounts of a running container.
- [x] 40.11 (for 0.40.0): correct owners of image files for users other than root. `RUN` steps can `chown` and switch users, and the layer records the owners. Volumes get the owners at copy-up too.
- [x] 40.13 (for 0.40.0): Engine API: a container joins every network that a `create` request names, as `docker compose up` sends it for a service with several `networks`.
- [x] 40.14 (for 0.40.0): `rmi --platform`, and the `platform` setting of the Engine API for push, save, load, history and inspect, with the platforms for `docker images --tree`, and API version 1.50.

## Desktop VM startup

- [u] [Start without shell exports](../design/desktop-vm-startup.md), reuse the macOS forwarder, verify agent readiness and support automatic npm selection and forced image refresh on both desktop platforms.
- [ ] Warn when the `bocker` WSL distribution comes from another Bocker version, and update it without losing images and volumes. Now only `machine rm` replaces it.
- [u] Shut the macOS VM down cleanly and in seconds with `machine stop`, instead of cutting its power after 30 seconds.
- [ ] Stop the containers before `machine stop` terminates the WSL distribution on Windows.
- [x] Remove `BOCKER_VM_IMAGE_SOURCE_TYPE=npm` from the banners of the VM image packages; it isn't needed since 0.33.0.

## User to-do

- [x] Verify the Bocker 0.30.0 VM release and all 14 npm packages.
- [x] Release Bocker 0.31.0: the VM images and all 14 npm packages, with provenance.
- [x] Release Bocker 0.32.0: the VM images and all 14 npm packages, with provenance.
- [x] Release Bocker 0.33.0: the VM images and all 14 npm packages, with provenance.
- [x] Release Bocker 0.33.1 with the fixes from the Mac acceptance test: the VM images and all 14 npm packages, with provenance. The packages were approved with no recorded Mac or Windows test; that test is the UAT ticket below.
- [x] List the npm packages in the notes of each draft release, and show the run ID, the inputs and the release links in the summaries of both release workflows ([#98](https://github.com/sugatoray/bocker/pull/98)).
- [x] Release Bocker 0.34.0 with VM images and all 14 npm packages.
- [x] Prepare Bocker 0.35.0 in [#274](https://github.com/sugatoray/bocker/pull/274). Both Linux builds, all 14 package manifests, the banner and the recorded CLI tour use 0.35.0.
- [x] Release Bocker 0.35.0 with VM images and all 14 npm packages, with provenance. The rest of native acceptance is the UAT ticket below.
- [x] Prepare Bocker 0.36.0: the version, the changelogs, the banner, the CLI tour and the acceptance guide, in [#294](https://github.com/sugatoray/bocker/pull/294).
- [x] Release Bocker 0.36.0 with VM images and all 14 npm packages, with provenance. The Mac script passed with the published packages; the rest of native acceptance is the UAT ticket below.
- [x] Prepare Bocker 0.37.0: the version, the changelogs, the banner, the CLI tour and the acceptance guide, in [#367](https://github.com/sugatoray/bocker/pull/367).
- [x] Release Bocker 0.37.0 with VM images and all 14 npm packages, with provenance. The Mac script passed with the published packages; the rest of native acceptance is the UAT ticket below.
- [x] Prepare Bocker 0.38.0: the version, the changelogs, the banner, the CLI tour and the acceptance guide, in [#415](https://github.com/sugatoray/bocker/pull/415).
- [x] Prepare Bocker 0.39.0: the version, the changelogs, the banner, the CLI tour and the acceptance guide, in [#420](https://github.com/sugatoray/bocker/pull/420).
- [x] Prepare Bocker 0.40.0: the version, the changelogs, the banner, the CLI tour and the acceptance guide, in [#428](https://github.com/sugatoray/bocker/pull/428).
- [ ] Release Bocker 0.40.0 with VM images and all 14 npm packages, with provenance.
- [x] Release Bocker 0.39.0 with VM images and all 14 npm packages, with provenance. The rest of native acceptance is the UAT ticket below.
- [x] Release Bocker 0.38.0 with VM images and all 14 npm packages, with provenance. The Mac script failed once with the published packages, at step 5 (the next ticket), and then passed completely.
- [u] Let the Bocker VM wait for its network before it says that it is ready. The first pull after a start could fail with `failed to lookup address information`, as in step 5 of the Mac test of 0.38.0. Test: `test_the_agent_waits_until_the_network_is_up` (`test_guest_image.py`). **Left:** several first starts on a Mac with the new image.

- [x] Check networks on the real youki: named networks, name lookup, isolation, connect, published ports and Compose ran in the VM image under QEMU in December 2026, and the guest self-test covers the main cases. Left from the list in `docs/design/networks-b2.md`: the case without `newuidmap` (`setgroups` denied) and members after `kill -9` of the holder.

## Day-to-day Linux workflows

- [x] Add `--pull=missing|always|never` to container run and create.
- [x] Add `tag`, `image tag`, `image pull`, and `rmi`.
- [x] Add `save` and `image save` with stdout and file output.
- [x] Add filesystem image import from files and stdin, and image history with table and JSON output.
- [x] Normalize Docker image references and support short image IDs.
- [x] Expand import with remote URLs, `--change`, and `--platform`. Expand history with Go templates, platform selection, and recorded Dockerfile steps.
- [x] Load and export native OCI image-layout archives with platform selection and digest verification.
- [x] Add local image listing filters and formatting.
- [x] Add batch image removal.
- [x] Add local image pruning.
- [x] Add private registry login/logout, authenticated pulls, and single-platform push.
- [x] Bundle a persistent local registry and authenticated web dashboard with a shell-configurable port.
- [x] Add registry tag deletion and offline garbage collection with a dry run.
- [x] Add TLS and repository-scoped authorization for sharing Bocker Registry.
- [x] Add Docker credential helpers and Docker config import.
- [x] Save `bocker login` in the system's credential store (`src/credentials.rs`), also from the VM. For 0.36.0. Tests: `registry_push` and `the_browser_interface_pulls_with_a_login_from_the_hosts_store` (machine).
- [u] Check the keychain on a Mac and the Credential Manager on Windows: [UAT](../../meta/UAT.md) steps 27 and 24.
- [x] Optional HTTPS on localhost: `registry https setup`, `status` and `remove`, and `registry serve --https` (`src/local_https/`). For 0.36.0. Tests: `local_https`, `relays_a_registry_over_https` (desktop_ui) and `hub_registry.py`.
- [u] Check `registry https` on a Mac and on Windows: [UAT](../../meta/UAT.md) steps 28 and 25.
- [x] Add registry search and explicit registry pull platform selection.
- [x] Add multi-platform index management and publishing, and `--platform` for create and run.
- [x] Add container restart for non-TTY containers.
- [x] Extend detached start and restart to TTY containers.
- [x] Add follow mode for detached container logs.
- [x] Add container kill with custom signals and batch names.
- [x] Add container wait with saved exit codes.
- [x] Pause and unpause containers using the cgroup freezer.
- [x] Prune stopped and never-started containers with age and label filters.
- [x] Resolve stable container IDs and unique prefixes.
- [x] Report container IDs and writable-layer space in prune output.
- [x] Rename running and stopped containers.
- [x] List container processes with top and selected columns.
- [x] Start, stop and remove multiple containers with per-target results.
- [x] Report live and one-shot container statistics.
- [x] Add container list, kill and wait aliases and continue batch wait after errors.
- [x] Attach to detached non-TTY executions with input and common signal forwarding.
- [x] Support raw terminal input and default or custom detach keys for attach.
- [x] Support separate output streams and terminal resizing.
- [x] Support foreground detach keys and additional signal forwarding.
- [x] Add container file copy and tar streams for the stored root filesystem.
- [x] Export a container's stored filesystem to a tar archive.
- [x] Report filesystem changes with diff.
- [x] Commit a container to a new local image.
- [x] Read environment files and host environment overrides.
- [x] Support container labels and label files.
- [x] Apply image and container stop signals and timeouts.
- [x] Add health checks and restart policies to containers, Dockerfile builds and Compose services.
- [x] Add resource limits, `update`, and compatible runtime and security flags.
- [x] Add container users and supplementary groups beyond the single-user mapping.

## Project workflows

- [x] Centralize npm keywords for all 14 packages and test that the root maintenance package stays private.
- [x] Verify the rendered README tab for every Bocker package on npmjs.com after the 0.31.0 release.

- [x] Add a volume store and CLI management, file bind mounts, anonymous volumes, and configurable tmpfs mounts.
- [x] Add UDP publishing, port ranges, publish-all and `--expose`.
- [x] Add rootless named networks, service discovery, connect/disconnect and network inspection. B1 (network commands, stored config, IPAM, aliases, `--ip`, Compose project networks) is done; B2 (shared namespaces and a resolver) follows the accepted design note [`docs/design/networks-b2.md`](../design/networks-b2.md) in slices B2a to B2d: B2a (the network holder, started as an orphan) is done. B2b has the privileged refusal, generated `resolv.conf` and `hosts`, the holder's `started`/pidfd detach and in-place `connect`/`disconnect`, and CLI hot-plug for attached containers. B2b, B2c and B2d are done on the planned approach (youki joins the holder's namespaces by path), and checked with the real youki; see the user to-do above. B3 (outbound TCP through a userspace proxy in the holder, `--internal` with no route and no forwarded names; design [`docs/design/networks-b3.md`](../design/networks-b3.md)) is done. `--dns`, `--dns-search`, `--dns-option` and `--add-host` (Compose too) are done. Outbound UDP (TPROXY relay, design [`docs/design/networks-b3-udp.md`](../design/networks-b3-udp.md)) is done; ICMP (`ping`) is deferred by decision: it needs the host's `ping_group_range` and a raw-socket responder, for mostly diagnostic value. SCTP and other drivers stay out by design, as `meta/DOCKER_DEVIATION.md` says.
- [x] Close cheap deviations listed in `meta/DOCKER_DEVIATION.md`: create missing `-v` host directories, recursive bind mounts, multi-name `inspect` returning an array, and Docker's `ps` columns and status text.
- [x] Add Compose variables with `.env`, `--env-file` and `env_file`.
- [x] Wait for Compose `depends_on` conditions (`service_healthy`, `service_completed_successfully`).
- [x] Add Compose profiles.
- [x] Accept `x-` extension fields and YAML merge keys (`<<`) in Compose files.
- [x] Add attached Compose `up`, one-off `run` and `exec`, `stop`, `restart`, and several Compose files.

- [x] Run the keyword, BuildKit package and banner suites (part of `npm test` at the root) in CI, so that a stale banner or keyword list fails there.
- [x] Manage the repository's Python tools with uv (`pyproject.toml`, `uv.lock`), move the Python tests to pytest, and run them in CI with `make test-python`.
- [x] Run every Rust suite and the registry dashboard browser check in CI, in the Linux (engine suites) job.
- [x] Split `Bocker VM image release` into parallel jobs for each architecture, without a cache.
- [x] Refuse mounts that a symlink puts on a container's `/proc` (youki fix backported to 0.8.0).
- [ ] 40.10, first half (for 0.41.0): move to youki 0.9.0, about 30 days after its release (look at it around 21 January 2027). Delete `scripts/youki-proc-mounts.patch`: 0.9.0 has that fix. Keep the state-file, exec-user, setgroups and terminal-newlines patches: 0.9.0 has none of these fixes. The state-file, setgroups and terminal-newlines patches apply as they are, and exec-user applies after the rootless patch. Shorten `scripts/youki-rootless.patch`: its changes to `builder_impl.rs` are in 0.9.0, and the one to `init_builder.rs` moves to `cgroup_uses_systemd`. libcontainer 0.9.0 passes `cargo check` with the first three and the rootless patch; nothing has run yet.
- [x] Check weekly for new releases and advisories of youki, BuildKit, RootlessKit and vfkit, and for flaws in the crates that youki builds in.
- [ ] 40.10, second half (for 0.41.0): move RootlessKit from 2.3.6 to 3.x (3.4.0 came out on 2 December 2026). BuildKit v0.35.2 has v3.2.0 in its own rootless images. Bocker uses RootlessKit only with `--net=host`, so most changes, which are in the network and port drivers, don't reach it. It can move together with youki 0.9.0, because both need new VM images.
- [x] Compile youki once for each release: `Bocker VM image release` keeps its youki for 14 days, and `Bocker npm publish` packs it after a check that youki's version, patches and build script are the same. It saves about 4 minutes of an npm publish.
- [x] Refuse an npm publish from a VM image release run if a file that goes into the VM image, such as Bocker's code, has changed since that run.
- [x] Pin the Rust version in `rust-toolchain.toml` for every build and check, compare it and `uv.lock` in the VM image check, and report new Rust releases in the weekly check.
- [ ] Lock the GitHub Actions that the workflows use with `gh actions-lock` (`.github/workflows/actions.lock`), after the upstream check has run once. The maintainer runs the tool, because a Cloud session can't reach other projects' API. Then add a check for an outdated lockfile. Dependabot (`.github/dependabot.yml`) updates the lockfile together with an action. `actions/*` still use movable tags such as `@v6`.
- [~] Check the remaining entries of `meta/DOCKER_DEVIATION.md` against the code. A partial check in December 2026 found four stale ones.

## Engine and platform compatibility

- [u] Verify `bocker ui` on Apple silicon and Windows with WSL2. Follow Mac step 26 and Windows step 23 in [the acceptance guide](../../meta/UAT.md). Compare Images with `bocker images`, stop and start the VM, then close the page and check `bocker ps`.
- [u] Run steps 21 and 23 of the [acceptance test](../../meta/UAT.md) on a Mac: a restart and a day of use. `bash scripts/uat_mac_more.sh VERSION` runs them and goes on where it stopped. With this script, on an Apple M3 Max with macOS 15.6.1, steps 29 and 30 passed with 0.38.0 and 0.39.0 from npm, and step 22 with 0.39.0, after 40 minutes of sleep. Only tests with stand-ins have run its part for steps 21 and 23.
- [u] Browser interface: a dashboard as the opening view, and the preparations for a desktop app (`--json`, `--exit-with-stdin`, `desktop/ui/platform.js`, `make test-ui-webkit`). **Left:** a check on a Mac. Chromium and WebKit passed in Linux CI.
- [x] Browser interface: a link to the CLI tour, as **CLI reference**, compiled in and served at `/cli-tour`. For 0.37.0. Tests: `the_cli_reference_runs_only_its_own_script` (desktop_ui) and `part_reference` (`desktop_ui.py`).
- [u] Browser interface: the version beside the name, and **Diagnostics** with a report to copy. For 0.37.0. **Left:** a check on a Mac and on Windows, where the system's version comes from `sw_vers` and `ver`. Tests: `diagnostics_say_what_bocker_info_says` and `diagnostics_work_without_an_engine` (desktop_ui), and `part_diagnostics` (`desktop_ui.py`).
- [ ] Diagnostics: the last lines of the VM's log in the report, for a VM that doesn't start. They can hold personal details, so show them only on request.
- [ ] Deferred: a desktop app with Tauri, and Apple signing, which needs a paid account. See `meta/notes/bocker-ui/PROPOSAL.md` (Future Plan - Deferred).
- [u] Browser interface: a shell inside the VM on macOS and Windows. **Left:** a check on a Mac and on Windows with WSL2, with a VM image of the same build.
- [ ] Browser interface: build an image, browse files, and change the VM's resources.
- [u] Add a Docker Hub section to the browser interface: search, image pages, tags and pull, beside the images of the local registry.
- [x] Add `version`, `info`, `system df` and `system prune`, on the Engine API's documents (`src/system.rs`).
- [x] Add `--init` to `run` and `create`, with Bocker's own binary as the init (`src/containers/init.rs`).
- [x] Print Docker's `inspect` layout for containers, images, networks and volumes, with `--type` and `--size`.
- [x] Keep hard links in the images of `bocker build` (`snapshot` and `append_file` in `src/builder.rs`), and in `COPY` from the context and from stages. Tests: `builds_store_hard_links_once` (features) and `replayed_steps_leave_the_same_files` (build_mounts); also run with the real youki in the VM image.
- [x] Copy files with holes in `bocker build` (`snapshot` and `Copy::run` in `src/builder.rs`), and warn before a `COPY` or `ADD` of 1 GB or more from the context (`Copy::size_warning`). For 0.36.0. Tests: `builds_copy_files_with_holes` and `builds_warn_about_a_very_large_context_first` (features), and `a_snapshot_holds_files_with_holes_in_full` (unit).
- [ ] Find out why the first command over the vsock bridge sometimes exits with 125 in the VM self-test on a busy machine.
- [x] Serve the Docker Engine API from `bocker system service` on a Unix socket, so the `docker` CLI, Compose v2, SDKs and Testcontainers work with Bocker. Design: [`docs/design/engine-api.md`](../design/engine-api.md), in slices E1 to E6, each starting with failing tests in `tests/packages/bocker/engine_api.rs` that use raw HTTP and the real `docker` CLI. E1 is done: the service, `/_ping`, `/version`, `/info`, version prefixes and errors. E2 is done: read-only images, containers, networks, volumes and `/system/df`. E3 is done: changes without streams (containers, image tag, delete and prune, networks and volumes). E4 is done: logs, attach, streamed `wait` conditions, `AutoRemove`, resize, exec, pull through `images/create` and events, on the service's own HTTP layer. E5 is done: streamed request bodies (16 MiB cap with 413 for the rest), `images/get` and `images/load`, `/auth`, push with Docker's progress, the classic `/build` (`DOCKER_BUILDKIT=0`), `commit`, and `docker compose up -d`, `ps`, `logs` and `down` on a two-service project. E6 so far: the `bocker` Docker context, on-demand start, and the VM socket's first slice (vsock in the guest, `--forward` on the host). Bind-mount paths are rewritten through the shares. The macOS and Windows clients start the forwarder. TLS stays out by the user's decision.
- [x] Remove four of the E2 Engine API deviations, with Red/Green TDD, before E3 (done: `31db183`, `3771fa9`, `c6f611f`) (analysis: "Removing the E2 deviations" in [`docs/design/engine-api.md`](../design/engine-api.md)): real `SizeRw` in `/system/df` via `writable_size`; split `Entrypoint` and `Cmd` in container documents; the missing list filters and regex `name`; and `RepoDigests` saved at pull and push. Keep the missing `bridge` network.
- [x] Remove four E4 stream deviations with Red/Green TDD (done: `b5fa54e`, `eceffc4`): detach keys on any attached input, `docker import` through `images/create?fromSrc`, per-layer pull progress, and the client's `X-Registry-Auth` login.
- [x] Event log slice 1 and `bocker events` ([`docs/design/engine-api-events.md`](../design/engine-api-events.md)): `<store>/events.jsonl` written by every container and image change (with `kill`, `stop`, `restart`, `rename`, `update`, `import`, `load`, `pull`), rotation at 1 MiB, `GET /events` with Docker's replay rule, and `bocker events`/`system events` with `--since`, `--until`, `--filter`, `--format`.
- [x] Layer cache for `bocker build` (`src/builder/layer_cache.rs`): the changes of each `RUN`, `COPY`, `ADD` and `WORKDIR`, `--no-cache`, `builder prune`, 10 GB limit. Tests: `build_mounts` and `engine_api`; also run with the real youki in the VM image.
- [x] Network, volume and exec events (event log slice 2 and the events of slice 3), with the `network` and `volume` filters.
- [x] Keep setuid, setgid and sticky bits when image layers are unpacked, and unpack and remove files inside read-only directories without root. Test: `images_keep_special_modes_and_files_in_closed_directories` (container_files); also run with the real youki in the VM image.
- [x] Build arguments, labels and target stages in Bocker's builder, and in `POST /build`; `push` of every tag of a repository when no tag is given (done: `9bba77b`, `db7e542`, `011620e`): `ARG` with Docker's scoping, `--build-arg`, variable substitution (`$V`, `${V}`, `-`, `+`, `?` with or without `:`), `--label`, `--target`, several or no `-t`, `ADD` (archives unpacked, URLs downloaded), and `q` in `/build`.
- [x] Builder gaps (done: `9bc0bab`, `063dd4e`, `8d97c2d`, `2f996a3`): the `#`, `%` and `/` substitution forms; `COPY`/`ADD` `--chown`, `--chmod`, `--link` with layer owners; `ONBUILD`; `RUN --mount` (bind, cache, tmpfs, secret, ssh) with `bocker build --secret`/`--ssh`, `RUN --network` and `--security`. Tested by `features` and the new `build_mounts` suite, whose stand-in runtime makes the mounts for real.
- [x] `builder prune` (done: `0ecb487`): `src/builder/cache.rs` keeps a record and lock per cache mount; `bocker builder prune`; `BuildCache` in `/system/df` and `POST /build/prune`. Tests: `builder_prune_clears_unused_cache_mounts` (build_mounts) and `reports_and_prunes_the_build_cache` (engine_api, with `docker system df` and `docker system prune`).
- [x] BuildKit check (done; `docs/design/buildkit.md`): rootless `buildkitd` (RootlessKit, runc worker, subordinate IDs) runs real `RUN` steps here; with a buildx remote builder and `default-load=true`, plain `docker build` and `docker compose build` load into Bocker through `/images/load` with no API change. The docker driver would need `/grpc`, a `/session` translation and dockerd's `moby` exporter. youki as BuildKit's worker fails on this host's cgroup v1.
- [x] Ship BuildKit as a remote builder (option C in `docs/design/buildkit.md`): youki proved as BuildKit's worker on cgroup v2 (guest self-test, both architectures); optional `@bocker/buildkit` npm packages; `bocker buildkit info`, `start` and `stop`; `start` registers the buildx remote builder `bocker` and makes it the `bocker` Docker context's builder, checked with the real `docker buildx inspect bocker` and a real `docker build` into Bocker.
- [x] E6, local part: `bocker system service` creates the Docker context `bocker` without switching to it (the user chose no switch); after `docker context use bocker`, plain `docker build` uses Bocker's BuildKit (real-stack test).
- [x] On-demand start (E6; the user approved, Red/Green). The service takes a socket from systemd socket activation and exits after `--idle-timeout`; `bocker system service --install`/`--uninstall` writes and enables systemd user units; `bocker buildkit serve` starts BuildKit on the first connection behind its socket, and `--install` adds units for it. Left for the user: enabling the units on a host with a user systemd instance.
- [x] Rest of E6. The VM socket (the user approved, Red/Green): done, the guest serves the API on vsock port 2375, `system service --forward` relays the host socket to it, with `BOCKER_SHARES` it rewrites bind-mount paths in create requests and refuses unshared ones, Docker socket mounts reach the guest's own socket (`-H` repeats), `buildkit serve --forward` relays BuildKit to the guest's port 2376, container documents show host paths, and host-folder volumes work (also from `--mount volume-opt=`, Compose `driver_opts` and through the VM). The macOS client forwards to the VM by default (desktop slice 4); under WSL Docker tools go through a relay in the distribution per connection (named pipes on Windows). TLS on TCP stays out by the user's decision.
- [ ] Holdout H10: decide whether `bocker build` uses BuildKit too (one layer per step), asking the user first. Large images are copied into Bocker as an archive on each build; sharing BuildKit's content store could avoid it later.
- [x] Detect cgroup v1 hosts and say plainly that containers and BuildKit builds need cgroup v2. If cgroup v1 support matters later, extend `scripts/youki-rootless.patch` so rootless youki skips cgroups it can't create (as runc does), rather than shipping runc.
- [x] Fix the lifecycle tests that leave `bocker internal-monitor attached` processes running after their temporary store is removed.
- [x] Bring the CLI up to the Engine API: `bocker ps --filter` with the same keys as `/containers/json` (shared matching in `src/containers/engine.rs`), registry digests in `bocker images --digests` and `bocker image inspect`, and Docker's in-use check in `bocker rmi` (with `--force`), as `DELETE /images` has.
- [x] 38.9, one of its two tests (for 0.38.0): make `events_follow_a_running_containers_networks` (container_networks) reliable. Run alone on a Cloud machine, it failed 6 times out of 10 on `master` in December 2026, because the `disconnect` event of a removed container was not in the log yet or was missing. Find out which. It passed in CI.
- [u] Run the [desktop acceptance test](../../meta/UAT.md) with matching 0.40.0 clients and VM images on Apple silicon and Windows with WSL2. Check shared folders, forwarded ports, terminal input, resizing, restart and idle recovery. On the Mac include sleep, a day of use and upgrading an existing VM. The [Mac script](../../scripts/uat_mac.sh) covers steps 3–20 and 24, and passed with 0.35.0, 0.36.0 and 0.37.0 on a Mac with Apple silicon, and with 0.38.0 in the second of two runs (the first failed at step 5). With 0.39.0, step 15 failed, because the script expected the old `compose ps`; the rest passed. Steps 29 (Docker parity) and 30 (builds and `run`) passed with 0.38.0 and 0.39.0 from npm on an Apple M3 Max, and step 22 (40 minutes of sleep) with 0.39.0. Left on the Mac: steps 21 (restart), 23 (a day of use) and 25–28, step 31 (Compose, new in 0.39.0), step 32 (owners, platforms and the Engine API, new in 0.40.0), and an upgrade of an existing VM. Windows is untested. The [desktop design](../design/desktop-platforms.md) describes the platform packages, guest, command bridge and both VM drivers.
- [x] Ship opt-in npm VM packages (`@bocker/vm-<platform>`). Bocker prefers a matching installed package and downloads the image if the package is absent. `BOCKER_VM_IMAGE_SOURCE_TYPE=npm` requires the installed package. `default` and `download` select the configured download source.
