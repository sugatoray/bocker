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
| `bocker` | `-v` for the version (Bocker has `-V`) | 37.1 |
| `container` | `create`, `run`, `exec`, `logs`, `port` | 37.1 |
| `image` | `build`, `load` | 37.1 |
| `exec` | `-d`, `-e`, `--env-file`, `-w`, `--privileged`, `--detach-keys` | 37.2 |
| `logs` | `-n`/`--tail`, `--since`, `--until`, `-t`, `--details` | 37.3 |
| `network inspect`, `volume inspect` | `-f`/`--format`. `network inspect` also `-v` | 37.4 |
| `run`, `create` | `-d` together with `--rm`, `create --rm`, `-h`/`--hostname`, `--domainname`, `--cidfile`, `--annotation`, `-q` | 37.5 |
| `run`, `create` | `--sysctl`, `--umask`, `--oom-score-adj`, `--ipc`, `--pid`, `--uts`, `--cgroupns`, `--cgroup-parent`, `--userns host` | 38.1 |
| `run`, `create` | `--device`, `--volumes-from`, `--volume-driver`, `--mac-address` | 38.2 |
| `run`, `create` | `--log-driver`, `--log-opt`, `-a`/`--attach`, `--health-start-interval` | 38.3 |
| `build` | `-q`, `--pull`, `--iidfile`, `--add-host`, `--shm-size`, `--ulimit`, `-f -`, and a context from stdin | 38.6 |
| `pull`, `push` | `-a`, `-q`. `push` also `--platform` | 38.7 |
| `load`, `save`, `image inspect`, `images` | `load -q`, `save --platform`, `image inspect --platform`, `images -a` | 38.7 |
| `network create`, `network connect` | `create --ip-range`, `--aux-address` and `--ipam-opt`. `connect --gw-priority` | 38.8 |
| `compose` | 20 commands and most options: see [Compose](#compose) | 39.x |
| `images --tree` | The whole command option | 40.5 |
| `manifest`, `commit` | `manifest inspect -v`, `manifest annotate --os-version` and `--os-features`, `commit --no-pause` | 40.8 |

`run -h` shows Bocker's help. In Docker it sets the hostname, so a script with `run -h web IMAGE` gets help text and exit status 0.

### Exit status

Bocker uses 125 for almost every failure. Scripts can't tell a missing program from a broken Bocker. All in 37.6.

| Case | Docker | Bocker |
| --- | --- | --- |
| `run` or `exec` of a program that does not exist | 127 | 255 |
| `run` of a file that is not executable | 126 | 255 |
| `exec`, `logs`, `stop`, `start`, `rm`, `kill`, `wait`, `cp`, `attach` or `port` with an unknown container | 1 | 125 |
| `tag`, `save`, `load`, `pull`, `push`, `volume` and `network` failures | 1 | 125 |
| `build` and `compose` failures | 1 | 125 |
| An unknown option | 125 (`compose`: 1) | 2 |
| A missing argument or an unknown command | 1 | 2 |
| `bocker`, `bocker container` or `bocker image` alone | 0, with the help | 2, with the help |
| `rm -f` of a container that does not exist | 0 | 125 |

`run` and `create` keep 125 for their own failures, as in Docker.

### Behavior

| What happens | Docker | Bocker | Item |
| --- | --- | --- | --- |
| `logs` of a container that ran in the foreground | Shows the output | “only detached containers have stored output” | 37.3 |
| `inspect -f '{{.Config.Cmd}}'` | `[sh -c x]` | `[String("sh"), String("-c"), String("x")]` | 37.4 |
| `\t` in the `--format` of `images`, `volume ls`, `network ls`, `search` and `stats` | A tab | The two characters `\t` | 37.4 |
| `volume inspect` and `network inspect` of an unknown name | `[]` on stdout, then the error | Only the error | 37.4 |
| `run -d` and `create` print | The ID | The name | 37.7 |
| The name of a container without `--name` | `dreamy_saha` | `container-A9n7gt` | 37.7 |
| `HOSTNAME` in the environment | Set | Missing | 37.5 |
| `run -it` when stdin is not a terminal | Refused, status 1 | Runs | 37.5 |
| `COMMAND` in `ps` | `"sh -c 'echo a; …"` | `"sh -c echo a; …"`, without the inner quotes | 37.5 |
| Dockerfile heredocs (`COPY <<EOF`, `RUN <<EOF`) | Work | “HELLO requires at least one argument” | 38.4 |
| `# escape=` directive, `MAINTAINER` | Work | Errors | 38.4 |
| `COPY --from=IMAGE`, `--exclude`, `--parents` | Work | Errors | 38.5 |
| `NAME.dockerignore` beside a Dockerfile | Used | Ignored | 38.6 |
| `images` | IMAGE, ID, DISK USAGE, CONTENT SIZE, EXTRA | REFERENCE and IMAGE ID | 38.7 |
| Ctrl+C on `run --rm` without `-t` | Stops and removes the container | The container stays | 38.9 |
| `stop` and `die` events | `die` first | Sometimes `stop` first | 38.9 |
| `compose ps` | Seven columns, running containers only | NAME, IMAGE and STATUS, stopped ones too | 39.6 |
| `compose logs` | `a-1  \| text` | `==> a <==` headings | 39.6 |
| `compose config` | Only what is set | Also `null` and empty settings | 39.7 |
| `top CONTAINER aux`, `top -o user` | Work | “unsupported” | 40.7 |
| `docker ps -s` through Bocker's Engine API | Real sizes | No sizes | 40.1 |
| `docker stats` through Bocker's Engine API | Works | No endpoint | 40.1 |
| `export`, `diff`, `commit` and `cp` of files that belong to another container user | Work | Can't read them | 40.6 |
| `cp` with a mounted volume | Reads the volume | Reads the folder below it | 40.9 |

### Compose

**Commands that are missing:** `start`, `create`, `kill`, `rm`, `pause`, `unpause` (39.5); `images`, `ls`, `port`, `top`, `stats`, `events`, `version`, `volumes`, `wait` (39.6); `cp`, `export`, `commit`, `attach`, `push` (39.8).

**Options that are missing:**

- `up`: `--no-build`, `--pull`, `--no-recreate`, `--remove-orphans`, `--no-start`, `-V`, `--always-recreate-deps`, `--quiet-pull`, `-y` (39.5).
- `down`: `--rmi`, `--remove-orphans`, `-t` (39.5).
- `ps` and `logs`: all of them (39.6).
- `config`: all 20 (39.7). `compose --project-directory`, `--progress`, `--ansi`, `--parallel` and `--dry-run` (39.7).
- `build`: `--build-arg`, `--no-cache`, `--pull`, `-q`, `--with-dependencies` (39.4). `pull`: `-q`, `--policy`, `--ignore-pull-failures` and others (39.5).

**File settings.** Docker's schema has 87 service settings, and Bocker takes 26. An unknown one is an error, so many real files don't start.

| Settings | Item |
| --- | --- |
| `labels`, `label_file`, `hostname`, `domainname`, `tmpfs`, `stop_signal`, `stop_grace_period`, `shm_size`, `ulimits`, `cpuset`, `cpu_shares`, `cpu_quota`, `cpu_period`, `mem_reservation`, `memswap_limit`, `platform`, `pull_policy`, `annotations`, `init`, `deploy.resources` | 39.2 |
| `sysctls`, `devices`, `ipc`, `pid`, `uts`, `cgroup`, `cgroup_parent`, `userns_mode`, `umask`, `oom_score_adj`, `logging`, `volumes_from`, `healthcheck.start_interval` | 39.2, after 38.1 to 38.3 |
| The long form of `volumes`; `name`, `external` and `labels` of volumes and networks; `ipam`; `secrets` and `configs` | 39.3 |
| `build` beyond `context` and `dockerfile`: `args`, `target`, `labels`, `tags`, `secrets`, `ssh`, `no_cache`, `pull`, `network`, `extra_hosts`, `dockerfile_inline` and others | 39.4 |

## 3. To discuss

Nobody builds these before the maintainer answers.

| No. | Now | Question | Suggestion | When |
| --- | --- | --- | --- | --- |
| H5 | `build`, `pull`, `push` and `compose up` print one line for each result. Docker prints its progress. | Show Docker's progress? | Keep `build`, and add Docker's `Digest:` and `Status:` lines to `pull` | Later |
| H6 | `login` takes a password only with `--password-stdin`. Docker also asks for it, and takes `-p`. | Ask for it in a terminal? Take `-p`? | Ask: yes. `-p`: no, because other users can see it. | Later |
| H7 | Some options can't work without root or a daemon: `--blkio-*`, `--cpu-rt-*`, `--memory-swappiness`, `--oom-kill-disable`, `--device-cgroup-rule`, `--gpus`, `--storage-opt`, `--runtime`, `--isolation`, `--link`, `--use-api-socket` | Refuse them, or accept them with a warning? | Refuse, with a message that gives the reason | Later |
| H10 | `bocker build` uses its own builder. `buildx`, `bake`, `--output`, `--cache-from`, `--cache-to` and builds for many platforms need BuildKit. | Should `bocker build` use BuildKit when it is installed? | None yet | After 0.38.0 |

### Answered

The maintainer answered these on 1 January 2027.

| No. | Subject | Answer | Item |
| --- | --- | --- | --- |
| H1 | Compose `extends` and `include` | Build | 39.9 |
| H1 | Compose scaling, with `--index` | Build | 39.10 |
| H1 | Compose `up --wait` | Build | 39.11 |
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
