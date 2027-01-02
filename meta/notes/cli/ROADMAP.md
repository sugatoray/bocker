# Roadmap for Docker parity: 0.37.0 to 0.40.0

Written on 1 January 2027. It turns group 2 of the [parity gaps](PARITY_GAPS.md) into work. [`PLAN.md`](../../../docs/.scrolls/PLAN.md) holds the status of each item.

- Every item can be built and tested on Linux, without a check by hand on macOS or Windows.
- Build only what has a number here. The open [holdouts](PARITY_GAPS.md#3-to-discuss) (H5, H6, H7 and H10) wait for the maintainer.
- Leave everything in [`DOCKER_DEVIATION.md`](../../DOCKER_DEVIATION.md) as it is. The only exceptions are the entries that 37.7, 39.2, 39.9 to 39.12 and 40.11 close. 40.14 also changes the API version in the entry of the Engine API server. The maintainer approved these on 1 January 2027. Each item updates its entry.

Sizes: **S** is up to about 300 changed lines with tests, **M** up to 800, and **L** more.

## How the work is split

- Each version has **lanes**. Items in different lanes change different source files, so they can be built at the same time.
- Items in one lane change the same files. Build them in order, each on top of the one before.
- All paths below are in `src/packages/bocker/src/`.

## Rules for sessions that work at the same time

1. **One item, one branch, one PR, one issue.** Give the PR and the issue the milestone of the version.
2. **Base.** Start from the branch in the “Needs” column. When another PR must go below yours, merge its branch into yours. Do not rewrite a branch that is pushed.
3. **Stack order** is the order of the numbers. Before the merge, each PR gets the one before it as its base.
4. **Stay in your files.** If you need a file of another lane, say so in the PR, and make the smallest change.
5. **New code goes in a new file** in the folder of its parent. `cli.rs` gets only the option and the call.
6. **Red/Green TDD.** Run the command in real Docker first ([how](COMPARE_WITH_DOCKER.md)), and write the failing test from its output and status.
7. Do not add `run-ci`, and do not merge. The maintainer does both.

### Files that collide anyway

| File | Rule |
| --- | --- |
| `src/cli.json` | Generated. Never merge it by hand: take either side, and generate it again. |
| `docs/cli-tour/cli-tour.html` and its help recording | Generated. Run `npm run tour:help -- PATH_TO_BOCKER` again after each merge. Only the release item records the sessions. |
| `docs/feature-dashboard.html` | Generated. Take either side, and run `python scripts/refresh_dashboard.py` again. |
| `cli.rs`, `client.rs` (the help text) | 37.1 moves the options to files of their own. After it, add only lines, next to the command that you change. |
| `CHANGELOG.md` (root and package) | Add your own lines under `[Unreleased]`. In a conflict, keep both sides. |
| `meta/FEATURES.md`, `meta/DOCKER_DEVIATION.md` | Change only the section of your feature. |
| `docs/.scrolls/PLAN.md` | Change only the mark of your ticket. |
| `GAP_ANALYSIS.md`, `GAP_CONTEXT.md` | Remove only the gap that you close. |
| `HANDOFF.md`, `SPEC.md`, `WISDOM.md`, `docs/docker-cli-parity.md` | The last item of each version updates them for all. Put your notes for them in the PR description. |
| `tests/packages/bocker/features.rs`, `lifecycle.rs`, `engine_api.rs` | Put new tests in a new file with the name of the item's subject, and add its target to `Cargo.toml`. |
| `containers.rs` (`Create`) | Only lanes named “run” add fields. |

## 0.37.0: everyday commands

#293, #296, #298 and the PR with this plan come first, in that order.

| Item | What it does | Size | Files | Needs | Lane |
| --- | --- | --- | --- | --- | --- |
| **37.1** | Move the options of `run`, `create`, `exec`, `logs`, `pull` and `push` from `cli.rs` to files of their own, without a change in behavior. Then add the missing `container` and `image` forms, and `-v`. | M | `cli.rs`, new `cli/` | This plan | cli |
| **37.2** | `exec`: `-d`, `-e`, `--env-file`, `-w`, `--privileged`, `--detach-keys`. Compose and the Engine API already have most of it (`ExecSpec`). | M | New `containers/exec.rs`, `cli/exec.rs` | 37.1 | exec |
| **37.3** | `logs`: `--tail`, `--since`, `--until`, `-t`, `--details`. Save a time with each piece of output, and still read the old files. Save the output of foreground containers. The Engine API uses the same reader. | L | New `containers/logs.rs`, `containers/execution.rs` and `execution/streams.rs`, `engine_api/stream.rs`, `cli/logs.rs` | 37.1 | run |
| **37.4** | Templates: lists as `[a b]`, real tabs and line ends in every list (Docker leaves `\t` alone in `inspect`, `events`, `info` and `version`), one shared helper. `-f` for `network inspect` and `volume inspect`, and `[]` for an unknown name. | M | `events/format.rs`, `events.rs`, `networks.rs`, `volumes.rs`, `image/list.rs`, `registry/search.rs`, `containers/stats.rs`, `containers/ps.rs`, `system/usage.rs`, `engine_api/inspect.rs` | This plan | format |
| **37.5** | `run` and `create`: `-d --rm`, `create --rm`, `-h`/`--hostname`, `--domainname`, `--cidfile`, `--annotation`, `-q`. `HOSTNAME` in the environment, Docker's quotes in `ps`, and the refusal of `-t` without a terminal. | M | `containers.rs`, `containers/requested.rs`, `containers/engine.rs`, `cli/run.rs` | 37.3 | run |
| **37.6** | Exit statuses as in Docker: 126 and 127, 1 in place of 125 outside `run`, 125 and 1 for wrong options and arguments, and 0 for `rm -f` of nothing. Check that the VM client passes them on. This can break scripts, so list it under **Changed**. | M | `cli.rs`, `client.rs`, `main.rs`, `containers/execution.rs` | 37.2 to 37.5 | cli |
| **37.7** | `run -d` and `create` print the full ID, as in Docker, not the name. A container without a name gets one of two words, such as `dreamy_saha`, also through the Engine API. This can break scripts, so list it under **Changed**. | M | `containers.rs`, new `containers/names.rs`, `cli/run.rs` | 37.6 | run |
| **37.8** | Several `label` filters must all match, in `ps`, `events` and the lists of the Engine API. `docker compose exec` entered the container of another service. Found in the work for 0.40.0. | S | `containers/engine.rs`, `events.rs`, `engine_api/read.rs` | None | api |

- **At the same time:** 37.1 and 37.4 now. After 37.1: 37.2 and 37.3.
- **One at a time:** 37.5 after 37.3, then 37.6, then 37.7.

## 0.38.0: more of `run`, images and builds

| Item | What it does | Size | Files | Needs | Lane |
| --- | --- | --- | --- | --- | --- |
| **38.1** | `--sysctl`, `--umask`, `--oom-score-adj`, `--ipc`, `--pid`, `--uts`, `--cgroupns`, `--cgroup-parent`, `--userns host`. Refuse what the kernel refuses without root, and say why. | L | `containers.rs`, `containers/runtime_options.rs`, `containers/requested.rs`, `cli/run.rs` | 37.6 | run |
| **38.2** | `--device` (as a bind of the host's device), `--volumes-from`, `--volume-driver local`, `--mac-address` | M | `containers/mounts.rs`, `containers.rs`, `networks/wiring.rs`, `cli/run.rs` | 38.1, 38.8 | run |
| **38.3** | `--log-driver json-file`, `local` and `none`, `--log-opt max-size` and `max-file`, `-a`, `--health-start-interval` | M | `containers/execution/streams.rs`, `containers/supervision.rs`, `containers/logs.rs`, `cli/run.rs` | 38.2, 38.9 | run |
| **38.4** | Dockerfile parser: heredocs, `# escape=`, `# syntax=` as a comment, `MAINTAINER` | M | New `builder/parser.rs`, `builder.rs` | This plan | build |
| **38.5** | `COPY` and `ADD`: `--from=IMAGE`, `--exclude`, `--parents`, `ADD --checksum` | M | New `builder/copy.rs`, `builder.rs` | 38.4 | build |
| **38.6** | `build -q`, `--pull`, `--iidfile`, `--add-host`, `--shm-size`, `--ulimit`, `-f -`, a Dockerfile or an archive from stdin, and `NAME.dockerignore` | M | `builder.rs`, `builder/run.rs` | 38.5 | build |
| **38.7** | `pull -a` and `-q`, `push -a`, `-q` and `--platform`, `load -q`, `save --platform`, `image inspect --platform`, `images -a`, and Docker 29's table for `images` | L | `registry.rs`, `image/list.rs`, new `image/table.rs`, `image/save.rs`, `cli/images.rs`, `engine_api/inspect.rs` | 37.4, 37.6 | image |
| **38.8** | `network create --ip-range`, `--aux-address` and `--ipam-opt`, `connect --gw-priority` | M | `networks.rs`, `networks/wiring.rs`, `networks/holder.rs` | 37.4, 37.6 | network |
| **38.9** | Reliability: remove the container at Ctrl+C on `run --rm`, write the events in Docker's order (`kill`, `stop`, `die`), drop the caller's group for other users, and repair two tests: `detach_keys_end_attach_without_a_terminal` (`engine_api`) leaves a container and its monitor behind, and `events_follow_a_running_containers_networks` (`container_networks`) fails at random | M | `containers/execution.rs`, `containers/cleanup.rs`, `containers/users.rs`, `events.rs` | 37.6 | events |
| **38.10** | `machine stop` says when it waits for a start or a download. `machine start` refuses a macOS data folder with characters outside ASCII, and says why. Both are testable with the stand-in VM. | S | `machine.rs`, `machine/vfkit.rs` | This plan | machine |
| **38.11** | What 38.5 left out: `--chmod` with letters, `ADD` of Git repositories with `--keep-git-dir`, and `ADD --unpack`. `COPY --from` a later stage stays an error, because Docker refuses it too. | M | New `builder/git.rs` and `builder/mode.rs`, `builder/copy.rs` | 38.6 | build |
| **38.12** | `build` skips the stages that the target doesn't need, and takes files that their owner can't read, as after `RUN chmod 000`. The second isn't part of 40.6: these files belong to the user, and only their mode is in the way. | M | New `builder/plan.rs`, `builder.rs`, `builder/layer_cache.rs`, `builder/copy.rs`, `builder/run.rs` | 38.11 | build |
| **38.13** | `registry serve` over HTTP answers a TLS attempt at once, so that `docker push` and `pull` fall back to HTTP without waiting 10 seconds. | S | New `local_registry/front.rs`, `local_registry/mod.rs`, `bridge/splice.rs` | 38.7 | image |
| **38.14** | `/sys` in a container: the kernel's `sysfs` and the container's cgroup, read-only. The long form of `--network`, such as `name=NET,alias=NAME,ip=IP,mac-address=MAC,gw-priority=NUMBER`. Found in 38.2 and 38.3. | S | New `containers/sysfs.rs` and `containers/network_option.rs`, `containers.rs`, `cli/run.rs` | 38.3 | run |

- **At the same time:** 38.4 and 38.10 now, because no 0.37.0 item touches their files. After 37.6: 38.1, 38.7, 38.8 and 38.9, beside the build lane.
- **One at a time:** 38.1, 38.2, 38.3, 38.14. Also 38.4, 38.5, 38.6, 38.11, 38.12.

## 0.39.0: Compose

| Item | What it does | Size | Files | Needs | Lane |
| --- | --- | --- | --- | --- | --- |
| **39.1** | Split `compose.rs` into the file model, the command line and each command, without a change in behavior | M | `compose.rs`, new `compose/cli.rs`, `compose/model.rs`, `compose/project.rs`, `compose/service.rs` and a file for each command | 38.3 | model |
| **39.2** | Service settings for everything that `run` can do: `labels`, `hostname`, `tmpfs`, `ulimits`, `logging`, `init`, `deploy.resources` and about 30 others | L | `compose/model.rs`, `compose/service.rs`, new `compose/settings.rs`, `compose/up.rs` | 39.1 | model |
| **39.3** | The long form of `volumes`; `name`, `external` and `labels` of volumes and networks; `ipam`; `secrets` and `configs` from files and variables | L | `compose/model.rs`, new `compose/resources.rs` | 39.2 | model |
| **39.4** | All `build` settings that `bocker build` has, and the options of `compose build` | M | `compose/build.rs`, `compose/model.rs` | 39.3, 38.6 | model |
| **39.5** | `start`, `create`, `kill`, `rm`, `pause`, `unpause`, and the missing options of `up`, `down`, `pull` and `run` | L | `compose/lifecycle.rs`, `compose/down.rs`, `compose/build.rs`, `compose/up.rs`, `compose/run.rs` | 39.2 | lifecycle |
| **39.6** | `ps` and `logs` as in Docker, with their options. `images`, `ls`, `port`, `top`, `stats`, `events`, `version`, `volumes`, `wait` | L | `compose/ps.rs`, `compose/logs.rs`, new `compose/report.rs` | 39.1, 37.3 | reports |
| **39.7** | `config` prints only what is set, and has Docker's options. `--project-directory`, `--progress`, `--ansi`, `--parallel`, `--dry-run` | M | `compose/config.rs`, `compose/cli.rs` | 39.1 | reports |
| **39.8** | `cp`, `export`, `commit`, `attach`, `push` | S | New `compose/files.rs` | 39.1 | files |
| **39.9** | Compose `extends` and `include`, as in Docker's merge rules | M | `compose/merge.rs`, new `compose/include.rs`, `compose/model.rs` | 39.4 | model |
| **39.10** | Compose scaling: `up --scale`, `scale`, the settings `scale` and `deploy.replicas`, and `--index` to choose one container. Containers get numbers, as in Docker. | L | `compose/up.rs`, `compose/lifecycle.rs`, `compose/run.rs`, `compose/ps.rs`, `compose/logs.rs`, `compose/files.rs`, new `compose/scale.rs` | 39.5 to 39.9 | lifecycle |
| **39.11** | `up --wait` and `--wait-timeout` | S | `compose/up.rs`, `compose/dependencies.rs` | 39.10 | lifecycle |
| **39.12** | `watch` and `up --watch`, with the setting `develop.watch`: `sync`, `rebuild`, `restart` and the actions that combine them | L | New `compose/watch.rs`, `compose/up.rs`, `compose/model.rs` | 39.11 | lifecycle |

- **At the same time, after 39.1:** 39.2, 39.6 and 39.8. After 39.2: 39.3 beside 39.5.
- **One at a time:** 39.2, 39.3, 39.4, 39.9. Also 39.6, 39.7. Then, when all of these are done: 39.10, 39.11, 39.12.
- **`compose/cli.rs`:** each item adds only its command: in `Action`, in `execute`, and in `sees_all_services` if the command is about the containers there are, whatever their profiles.

## 0.40.0: the Engine API, the browser interface and the hard parts

| Item | What it does | Size | Files | Needs | Lane |
| --- | --- | --- | --- | --- | --- |
| **40.1** | Engine API: `/containers/{id}/stats`, and `size` in the container list, so that `docker stats` and `docker ps -s` work | M | `engine_api/read.rs`, new `engine_api/stats.rs`, `containers/stats.rs` | 38.3 | api |
| **40.2** | Engine API: `create` takes the settings that got a `run` option in 0.37.0 and 0.38.0 (`Hostname`, `Devices`, `LogConfig`, `Sysctls` and others) | M | `engine_api/write.rs` | 38.3 | api |
| **40.3** | Browser interface: CPU and memory of containers, and forms to create volumes and networks | M | `desktop/ui/` | 40.1 | ui |
| **40.4** | Browser interface: a terminal in a container, through the `exec` of the Engine API | M | `desktop/ui/shell.rs`, `desktop/ui/shell.js` | 40.3 | ui |
| **40.5** | Keep a whole multi-platform index under one name: `images --tree`, `save`, `load` (with several platforms) and `push` | L | `store.rs`, `image/`, `registry.rs` | 38.7 | image |
| **40.6** | `export`, `diff`, `commit` and `cp` read the files of other container users, in a user namespace, as `rm` does | L | `containers/files.rs`, `containers/files/`, `containers/cleanup.rs` | 38.9 | files |
| **40.7** | `top` takes the options of `ps` that Docker's users type: `aux`, `-o user` and others | S | `containers/processes.rs` | 37.6 | top |
| **40.8** | `manifest inspect -v`, `manifest annotate --os-version` and `--os-features`, `commit --no-pause` | S | `image/manifest_list.rs`, `cli/images.rs` | 40.5 | image |
| **40.9** | `cp` reads and writes the mounts of a running container | L | `containers/files.rs`, `containers/files/` | 40.6 | files |
| **40.10** | Move to youki 0.9.0 and RootlessKit 3.x. Fix SIGPIPE with it: youki ignores the signal, and so do the processes of a container (`yes \| head -n 1` prints “Broken pipe”). Not before 21 January 2027, so it moved to 0.41.0. Check both in the VM image under QEMU. | L | `scripts/`, `guest/` | None | runtime |
| **40.11** | Correct owners of image files for users other than root. `RUN` steps can `chown` and switch users, and the layer records the owners. Volumes get the owners at copy-up too. | L | `image/layers.rs`, `builder.rs`, `builder/run.rs`, `volumes.rs`, `containers/cleanup.rs` | 40.5, 40.6 | owners |
| **40.13** | Engine API: a container joins every network that a `create` request names, as `docker compose up` sends it for a service with several `networks`. Found in 40.2. | S | `engine_api/create.rs`, `networks.rs` | 40.2 | api |
| **40.14** | `rmi --platform`, and the `platform` setting of the Engine API for push, save, load, history and inspect, with the platforms for `docker images --tree`, and API version 1.50. Found in 40.5. | M | `image/remove.rs`, `image/list.rs`, new `engine_api/platform.rs` and `engine_api/manifests.rs`, `engine_api/read.rs` | 40.8 | image |

- **At the same time:** 40.1, 40.2, 40.5, 40.6, 40.7 and 40.10.
- **One at a time:** 40.1, 40.3, 40.4. Also 40.5, 40.8, 40.14. Also 40.6, 40.9.
- **Last:** 40.11, after 40.5 and 40.6, because it changes how layers are unpacked and uses the user namespace of 40.6.

## The last item of each version

The release pull request is the last one in the stack, as [`MAINTAINERS.md`](../../MAINTAINERS.md#new-version) says. It also updates `HANDOFF.md`, `SPEC.md`, `WISDOM.md` and `docs/docker-cli-parity.md` for all items, and records the CLI tour again.

## What waits for a test by hand

These are built, or can't be built without the computer. Do not start them in this roadmap.

| What | Where | State |
| --- | --- | --- |
| The rest of the [acceptance test](../../UAT.md) | Mac steps 21 to 23, 25 to 28, 31 and 32, an upgrade of an existing VM, an Intel Mac | Built |
| The whole acceptance test | Windows with WSL2, and Windows on Arm | Built |
| `bocker ui` with its dashboard, VM shell, Diagnostics and Docker Hub section | Mac and Windows | Built |
| Logins in the keychain and the Credential Manager | Mac and Windows | Built |
| `registry https` | Mac and Windows | Built |
| A start of the VM without shell exports, and a clean `machine stop` | Mac and Windows | Built |
| Docker tools through WSL2 | Windows | Built |
| `compose watch` and `up --watch` with files that an editor on the computer changes (39.12) | Mac and Windows | Built |
| On-demand start with systemd user units | Linux with a user systemd | Built |
| A warning about a WSL distribution of another version, and an update that keeps its data | Windows | Not built |
| Stop the containers before `machine stop` ends the WSL distribution | Windows | Not built |
| The first command over the vsock bridge that sometimes exits with 125 | The VM on a busy machine | Cause unknown |

## Not scheduled

- The lines of the VM's log in Diagnostics, image builds, a file browser and the VM's resources in `bocker ui`.
- A desktop app, which the maintainer deferred.
- The lock file for GitHub Actions, which the maintainer makes.
