# Docker CLI and Bocker CLI: the differences

- **Docker:** CLI and Engine 29.10.2, Compose v5.8.1, Buildx v0.39.1. These were the installed versions on 1 January 2027, and 29.10.2 was the newest release.
- **Bocker:** 0.36.0 with #293, #296 and #298.
- **Method:** the help of all 282 Docker commands against `src/cli.json`, and the Compose file schema against `compose.rs`. About 210 command lines also ran in both programs. See [`COMPARE_WITH_DOCKER.md`](COMPARE_WITH_DOCKER.md).
- **Numbers such as 37.3** are items in the [roadmap](ROADMAP.md).

The maintainer's rule: a difference is not a fault by itself. Bocker is rootless, has no daemon, and installs from npm for one user. Thus each difference is in one of three groups.

| Group | Meaning | What to do |
| --- | --- | --- |
| [1. By design](#1-by-design) | It is in [`DOCKER_DEVIATION.md`](../../DOCKER_DEVIATION.md) | Leave it |
| [2. Not built yet](#2-not-built-yet) | Nobody has had the time | Build it, in the order of the roadmap |
| [3. To discuss](#3-to-discuss) | It can be either | Wait for the maintainer's answer. The [answers](#answered) so far are there too. |

## 1. By design

Everything in [`DOCKER_DEVIATION.md`](../../DOCKER_DEVIATION.md) stays as it is. The main subjects:

- No daemon, no root, one npm install, and a VM on macOS and Windows.
- The default network is isolated, and published ports listen on loopback.
- No `ping` to the outside, no SCTP, no IPv6, and only the `bridge` driver.
- 7 of Docker's 14 default capabilities, and `no-new-privileges` on.
- The hostname of a container is its name. (The option `--hostname` is missing, and is in group 2.)
- One layer for each build. No emulation of other platforms.
- `rmi` prints nothing, and `login` does not write to Docker's config.

Some entries in that file give “not implemented” as the reason. The maintainer chose which of them to build. The others stay. See [Answered](#answered).

These are also by design, by the maintainer's answers:

- Errors and help have Bocker's own words.
- No Docker contexts, plugins, Swarm or checkpoints. `BOCKER_HOST` is Bocker's way to another engine.
- The Engine API has no TLS, because its socket is private.

## 2. Not built yet

### Options and commands

| Command | Missing | Item |
| --- | --- | --- |
| `run`, `create` | `--log-opt` with `tag`, `labels`, `env`, `mode` and `max-buffer-size`, and the log drivers that send the output elsewhere, such as `syslog` | None yet |
| `compose` | A few options and settings: see [Compose](#compose) | None yet |
| `load` | Several platforms in `--platform`, which need the whole index of an image | 40.5 |
| `images --tree` | The whole command option | 40.5 |
| `manifest`, `commit` | `manifest inspect -v`, `manifest annotate --os-version` and `--os-features`, `commit --no-pause` | 40.8 |

### Exit status

37.6 gave Bocker the statuses of Docker. `create` returns 1 for its own failures, and 125 only for wrong options. An earlier version of this page said 125 for both.

| Case | Docker | Bocker |
| --- | --- | --- |
| `compose up -d` of a service whose program does not exist | 255 | 1 |
| `ps --filter x`, without a value | 125 | 1 |
| A missing file for `create --env-file` | 125 | 1 |

These stay until somebody needs them.

### Behavior

| What happens | Docker | Bocker | Item |
| --- | --- | --- | --- |
| A `RUN` step that reads a file closed to its owner, after `RUN chmod 000` | Works | “Permission denied”. The step has only the capability `NET_BIND_SERVICE`, not `DAC_OVERRIDE` | [H12](#3-to-discuss) |
| `ADD` of a Git repository on macOS and Windows | Works | Needs `git` in the VM image | Not planned: the image stays small |
| Archives with bzip2 or xz, in `ADD` and `build -` | Unpacked | `ADD` copies the file, and `build -` refuses it | Not planned |
| `run --network` more than once, and its `ip6=`, `link-local-ip=` and `driver-opt=` settings | One network for each option | One network, and errors that name the setting. Use `network connect` for more networks | None yet |
| A container on two or more networks in one `create` request of the Engine API, as `docker compose up` sends it for a service with two `networks` | All networks | Only the first, without an error. `docker network connect` adds the others | None yet |
| `compose logs`, if the output does not end with a line end | Leaves the last line out | Shows it | None: nothing gets lost |
| `compose logs` of several services | In any order | In the order of the names | None |
| `compose ps --format 'table {{.ExitCode}}'` | The heading is `<no value>` | `EXIT CODE` | None |
| `compose images --format json` | Also `LastTagTime` | Without it | None yet |
| Labels of Compose containers | Also `image`, `version` and `depends_on` | Without them | None yet |
| `yes \| head -n 1` in a container | Prints one line | Also prints “Broken pipe”, because the processes of a container ignore SIGPIPE. youki does that, so this needs a patch of youki | 40.10 |
| `compose config --no-interpolate` | Some lists and maps stay as they are | The same values, some in the long form | None |
| `compose up --scale web=-1`, `scale web=-1` | Exit status 0 | An error | None |
| `compose up --exit-code-from web` with several containers of `web`, if the first ends at once | Starts them all | Does not start the rest, because it starts one after the other | None |
| `compose --dry-run` | Two lines for each step, such as `Stopping` and `Stopped` | Only the result | [H5](#3-to-discuss) |
| `top CONTAINER aux`, `top -o user` | Work | “unsupported” | 40.7 |
| `export`, `diff`, `commit` and `cp` of files that belong to another container user | Work | Can't read them | 40.6 |
| `cp` with a mounted volume | Reads the volume | Reads the folder below it | 40.9 |

### Compose

**Options that are missing:**

- `up`: `--timestamps` and `--no-color` (none yet).
- `compose --progress json` ([H5](#3-to-discuss)).

**File settings.** Docker's schema has 94 service settings, and Bocker takes 68. An unknown one is an error, so many real files don't start.

| Settings | Item |
| --- | --- |
| `driver_opts`, `enable_ipv6` and more than one subnet of networks; `volume.subpath`, `bind.propagation` and the types `image`, `cluster` and `npipe` of `volumes` | None; also not in `network create` and `run --mount` |
| `build` with `additional_contexts`, `entitlements`, `isolation`, `privileged`, a `context` in Git or a `platforms` of another computer | None; also not in `bocker build` |
| `include` and `extends` of files from Git or OCI registries | None |
| `pull_policy` with `daily`, `weekly`, `refresh` and `every_…`; `pull_refresh_after`; `network_mode: service:NAME`; `links`; `attach`; `use_service_name_alias` and the other rare settings of a network | None yet |

## 3. To discuss

Nobody builds these before the maintainer answers.

| No. | Now | Question | Suggestion | When |
| --- | --- | --- | --- | --- |
| H5 | `build`, `pull`, `push` and `compose up` print one line for each result. Docker prints its progress. | Show Docker's progress? | Keep `build`, and add Docker's `Digest:` and `Status:` lines to `pull` | Later |
| H6 | `login` takes a password only with `--password-stdin`. Docker also asks for it, and takes `-p`. | Ask for it in a terminal? Take `-p`? | Ask: yes. `-p`: no, because other users can see it. | Later |
| H7 | Some options can't work without root or a daemon: `--blkio-*`, `--cpu-rt-*`, `--memory-swappiness`, `--oom-kill-disable`, `--device-cgroup-rule`, `--gpus`, `--storage-opt`, `--runtime`, `--isolation`, `--link`, `--use-api-socket` | Refuse them, or accept them with a warning? | Refuse, with a message that gives the reason | Later |
| H10 | `bocker build` uses its own builder. `buildx`, `bake`, `--output`, `--cache-from`, `--cache-to` and builds for many platforms need BuildKit. | Should `bocker build` use BuildKit when it is installed? | None yet | After 0.38.0 |
| H12 | A `RUN` step has only the capability `NET_BIND_SERVICE`, so it can't read a file that is closed to its owner. Docker's steps can, and so can `bocker run`. | Give `RUN` steps `DAC_OVERRIDE` too? | Yes: `bocker run` has it already, and in a step it only opens files of the user who builds | Open |

### Answered

The maintainer answered these on 1 January 2027.

| No. | Subject | Answer | Item |
| --- | --- | --- | --- |
| H1 | Compose `extends` and `include` | Build | 39.9 |
| H1 | Compose `watch` | Build | 39.12 |
| H1 | Compose `init` | Build | 39.2 |
| H1 | Owners of image files for users other than root, and `chown` in a `RUN` step | Build | 40.11 |
| H1 | The other “not implemented” entries of the deviations file | Leave as they are | None |
| H2 | `run -d` and `create` print the ID | Build | 37.7 |
| H3 | Names of two words, such as `dreamy_saha` | Build | 37.7 |
| H4 | Bocker's own words in errors and help | By design | None |
| H8 | No `context`, `plugin`, `-H`, `--config`, `-D`, `-l` or `--tls` | By design | None |
| H9 | No Swarm, `checkpoint`, `compose publish`, `compose bridge`, or Compose `models`, `provider` and `gpus` | By design | None |
| H11 | No TLS on TCP for the Engine API | By design | None |

**The entries of H1 that stay:**

- Compose `-f -`, `COMPOSE_ENV_FILES`, `--no-deps`, and the menu and colors of `up`.
- `--mount` with `bind-propagation` and `volume-subpath`.
- Seccomp profile files.
- `manifest push` with entries from other repositories.
- Identity tokens in `login`.
- `Untagged:` and `Deleted:` lines of `rmi`.
- The `attach`, `commit`, `health_status` and `prune` events, and exec sessions that outlive the service.
