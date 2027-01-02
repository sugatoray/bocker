# Changelog

All notable changes to `@sugatoray-ai/bocker` are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and versions follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html):

- **MAJOR** (`x.0.0`): a change that can break existing use, such as:
  - **CLI:** a removed or renamed command, option or alias, a changed default,
    an option that becomes required, or a different meaning, exit status or
    output format that scripts may rely on.
  - **Settings and data:** a removed or renamed environment variable, or a
    data folder layout that an existing installation can't use.
- **MINOR** (`0.x.0`): something new that keeps existing use working, such as a
  new command, option or alias.
- **PATCH** (`0.0.x`): a fix that changes nothing else.

While the version is `0.y.z`, a minor bump may still include breaking changes;
they are listed under **Changed** or **Removed** with a note.

## [Unreleased]

## [0.40.0] - 2027-01-02

This release has the users of an image own its files, as in Docker, keeps all platforms of an image under one name, and adds a terminal and the CPU and memory of containers to `bocker ui`. Docker tools can use more of Bocker, too. Read the entries marked **Breaking** first.

If you go back to an older Bocker later, its `bocker diff` lists the files of other owners as changed in containers that this version made.

### Changed

- **Breaking:** The Engine API refuses a new container with a setting that Bocker can't use, such as `docker run --log-driver syslog`, and says why. Before, it ignored the setting.
- **Breaking:** `bocker load` without `--platform` loads every platform in the archive, as Docker does, not only the one of your computer. `bocker load` also takes the name of an image from an OCI archive that Docker saved. Before, such an image could get a name like `3.22:latest`.
- **Breaking:** `bocker manifest inspect LIST MANIFEST` prints the manifest of that image, as Docker does, not its entry in the list. Use `-v` to see both. On macOS and Windows, this needs the new VM image.
- **Breaking:** `bocker top` shows the name of the user below `UID`, as Docker does, and start times in your time zone. Use `-o uid` for the number. `-e` and `-A` alone show four columns, as in `ps`. On macOS and Windows, this needs the new VM image.
- Files of an image belong to the users that the image says, as in Docker, and not all to root. Thus a program that runs as another user can write to its own folders without `chown`, in the container and in a new volume. This needs `newuidmap` and subordinate IDs. Containers and volumes that you have stay as they are. On macOS and Windows, this needs the new VM image.
- `RUN` steps of a build can use `chown`, switch to another user and read files that are closed to their owner, as in `bocker run`. The image keeps the owners. `COPY --from` and the archives of `ADD` keep them too, and `WORKDIR` creates its folder for the user of the image. Cache and secret mounts take `uid` and `gid`. The first build after the update runs every step again. On macOS and Windows, this needs the new VM image.
- `bocker push` and `bocker save` keep the original manifest of an image with several platforms, so its digest stays the same in the next registry. On macOS and Windows, this needs the new VM image.
- The Engine API reports version 1.50, which is the version of Docker Engine 28.2. It was 1.47. Older Docker clients still work. On macOS and Windows, this needs the new VM image.
- The sizes in `ps -s`, `system df` and `volume prune` also count files that belong to other users of the container. On macOS and Windows, this needs the new VM image.

### Added

- `docker stats` and `docker ps -s` work through the Engine API, with the real use and sizes of Bocker's containers. On macOS and Windows, this needs the new VM image.
- Docker tools can set more for a new container through the Engine API: the host name, annotations, kernel settings, devices, log options, a MAC address, the volumes of `-v TARGET` and of `--volumes-from`, and what a container shares with the host or with another one. Before, Bocker ignored these. On macOS and Windows, this needs the new VM image.
- `bocker ui` shows the CPU and memory of each running container, in the list and on the container's page.
- **Volumes** and **Networks** in `bocker ui` have a button that creates one. A network can have a subnet and a gateway of your choice, and can be closed to the internet.
- A new **Terminal** tab on a container's page in `bocker ui` opens a shell in that container. It stays open while you look at other pages, and ends when you close the page.
- Bocker keeps all platforms of an image under one name, as Docker 29 does. `bocker pull --platform linux/arm64 alpine` adds that platform to the `alpine` that you have, and `bocker images --tree` shows which platforms of an image are stored. `save` and `load` keep them together, with the original index and its digests, and `push` sends the whole image if all of it is stored. If not, `push` sends the platform of your computer, and says so. Images in your store keep working. On macOS and Windows, this needs the new VM image.
- `bocker load --platform` takes several platforms, separated by commas. On macOS and Windows, this needs the new VM image.
- `bocker manifest inspect -v` also shows the platform, the layers and the original bytes of each manifest. `bocker manifest annotate` has `--os-version` and `--os-features`. On macOS and Windows, this needs the new VM image.
- `bocker commit --no-pause` leaves the container running, as in Docker. `--pause=false` still works. On macOS and Windows, this needs the new VM image.
- `bocker rmi --platform linux/arm64 -f IMAGE` removes one platform of an image and keeps the others. On macOS and Windows, this needs the new VM image.
- With Bocker as its engine, `docker` takes `--platform` for `push`, `save`, `load`, `history`, `image inspect` and `rmi`, and `docker images --tree` shows the platforms. On macOS and Windows, this needs the new VM image.
- `bocker top` takes the usual options of `ps`, as Docker does: `aux`, `-elf`, `axf`, `-o pid,user,%cpu` with about 60 columns, and `--sort=-rss`. On macOS and Windows, this needs the new VM image.

### Fixed

- On macOS, the first `pull`, `run` or `build` after the Bocker VM started could fail with `failed to lookup address information: Try again`, because the VM had no network yet. The VM now answers only when its network is up. Without a network, it starts after about 10 seconds. This needs the new VM image.
- `docker compose up` connects a service to all of its `networks`, and `docker run` takes more than one `--network`. Before, the container joined only one of them, without an error. On macOS and Windows, this needs the new VM image.
- `bocker cp`, `export`, `diff` and `commit` work with files that belong to another user of the container, such as the data folder of a database. Before, they stopped with "Permission denied". Archives and new images also keep the right owners of these files, and `cp -a -` gives them back. On macOS and Windows, this needs the new VM image.
- `bocker cp` reads and writes the volumes and bind mounts of a container, as Docker does, whether it runs or not. Before, it used the folder below the mount, so a copy from a volume was empty and a copy into one was lost. It refuses to write to a read-only mount and to the root filesystem of a `--read-only` container. It also copies named pipes and leaves out sockets. On macOS and Windows, this needs the new VM image.
- `bocker cp - CONTAINER:PATH` keeps the time of each folder in the archive.

## [0.39.0] - 2027-01-02

This release brings `bocker compose` close to Docker Compose: nearly all of its commands, and most of its settings. That can change what scripts see: read the entries marked **Breaking** first.

### Changed

- **Breaking:** `compose up` replaces a container when its service or image changed, as Docker does. Before, it kept the old container until you used `--force-recreate`. Data in volumes stays, also in those without a name. `--no-recreate` keeps the containers, and containers from an older Bocker stay until you replace them once with `--force-recreate`. On macOS and Windows, this needs the new VM image.
- **Breaking:** `compose down` leaves the containers of services that the file no longer has, and those of `compose run` that ended. `up`, `create` and `run` name them in a warning, and `--remove-orphans` removes them. `down -v` also removes the volumes without a name. All of this is as in Docker.
- **Breaking:** `compose ps` prints the columns of Docker and only the containers that run. Use `-a` for all of them, and `--format json` or `-q` in scripts.
- **Breaking:** `compose logs` prints the name of the container before each line, as Docker does, in place of a `==> web <==` line above the output. All of it goes to standard output. After `logs`, `-f` now follows the output: write `compose -f FILE logs` to choose a file.
- **Breaking:** `compose config` prints the project as Docker does: only what the files set, with short forms written out, full paths, and the names and defaults filled in. Before, it also printed `null` and empty settings. Scripts that read the output may need a change. It doesn't make `compose up` replace containers. On macOS and Windows, this needs the new VM image.
- **Breaking:** `bocker attach` returns the exit status of the container when that ends, as Docker does. Before, it returned 0. On macOS and Windows, this needs the new VM image.
- `compose up --force-recreate SERVICE` leaves the containers of its dependencies, as in Docker. Use `--always-recreate-deps` to replace them too.
- `compose down -v` keeps a volume that the file calls `external`, also when the project made it earlier.

### Added

- Compose services have the settings that are also options of `bocker run`: `labels`, `label_file`, `hostname`, `domainname`, `tmpfs`, `ulimits`, `shm_size`, `logging`, `init`, `devices`, `sysctls`, `volumes_from`, `stop_signal`, `stop_grace_period`, `platform`, `pull_policy`, `mac_address`, `tty`, `stdin_open`, `expose`, `annotations`, `umask`, `oom_score_adj`, `ipc`, `pid`, `uts`, `cgroup`, `cgroup_parent`, `userns_mode`, and more limits for memory and CPU. The limits of `deploy.resources` and `deploy.restart_policy` also work. Before, each of them stopped the whole project with an error. On macOS and Windows, this needs the new VM image.
- Compose projects take `volumes` in the long form (`type`, `source`, `target` and the options of each type), and `secrets` and `configs` from files, variables or `content`. Volumes and networks can have a `name`, `labels` and `external: true`, and networks also `ipam` with a subnet, an address range and a gateway. Before, each of them stopped the whole project with an error. On macOS and Windows, this needs the new VM image.
- Compose builds have the settings of `bocker build`: `args`, `target`, `labels`, `tags`, `secrets`, `ssh`, `dockerfile_inline`, `no_cache`, `pull`, `network`, `extra_hosts`, `shm_size` and `ulimits`. `compose build` takes the services to build, and has `--build-arg`, `--no-cache`, `--pull`, `-q`, `--ssh` and `--with-dependencies`. On macOS and Windows, this needs the new VM image.
- Compose has the commands `start`, `create`, `kill`, `rm`, `pause` and `unpause`, as in Docker. On macOS and Windows, this needs the new VM image.
- More options of Docker in Compose: `up --no-build`, `--pull`, `--no-recreate`, `--remove-orphans`, `--no-start`, `-V`, `--always-recreate-deps`, `--quiet-pull`, `--quiet-build` and `-y`; `down SERVICE`, `--rmi`, `--remove-orphans` and `-t`; `pull SERVICE`, `-q`, `--policy`, `--include-deps`, `--ignore-buildable` and `--ignore-pull-failures`; `run -q`, `--quiet-pull`, `--quiet-build`, `--no-recreate` and `--remove-orphans`. On macOS and Windows, this needs the new VM image.
- Compose has Docker's commands that show something about a project: `images`, `ls`, `port`, `top`, `stats`, `events`, `version`, `volumes` and `wait`. All but `version` and `ls` also work without a Compose file, if you name the project with `-p`. On macOS and Windows, this needs the new VM image.
- `compose ps` and `compose logs` have the options of Docker: `ps` takes `-a`, `-q`, `--services`, `--status`, `--filter`, `--format`, `--no-trunc` and `--orphans`, and `logs` takes `-f`, `-n`, `-t`, `--since`, `--until`, `--index`, `--no-color` and `--no-log-prefix`. On macOS and Windows, this needs the new VM image.
- Containers of Compose have Docker's labels for the service, the number, the files and the folder of the project, so Docker tools can sort them through the Engine API. Containers that you made before get them from `compose up --force-recreate`.
- `bocker compose` has `cp`, `export`, `commit`, `attach` and `push`, as in Docker. They copy files between a service and your computer, save its files as an archive or an image, show its output until it ends, and publish the images that the project builds. On macOS and Windows, this needs the new VM image.
- Compose files can use `extends`, which takes the settings of a service from the same or another file, and `include`, which adds other Compose files to the project, with their own folder and variables. On macOS and Windows, this needs the new VM image.
- `compose config` has all options of Docker, such as `--format json`, `--services`, `--images`, `--variables`, `--hash`, `--no-interpolate`, `--resolve-image-digests` and `-o FILE`, and prints only the services that you name. On macOS and Windows, this needs the new VM image.
- `compose` has `--dry-run`, which says what a command would do and changes nothing, `--project-directory`, `--progress quiet`, which prints no steps, `--ansi never` or `always` for colors, and `--parallel`, which makes no difference. The long form of `ports` works too. On macOS and Windows, this needs the new VM image.
- **Several containers for a Compose service:** `compose up --scale web=3`, `compose scale web=3`, and the settings `scale` and `deploy.replicas`, as in Docker. `exec`, `cp`, `export`, `commit`, `attach` and `port` take `--index` to choose a container. On macOS and Windows, this needs the new VM image.
- `compose up --wait` starts the services in the background and returns when all of them run, or are healthy if they have a health check. It fails if one is unhealthy or ends, or after the seconds of `--wait-timeout`. `compose start` has both options too. On macOS and Windows, this needs the new VM image.
- `compose watch` and `compose up --watch` follow the files that `develop.watch` names. When one changes, Bocker copies it into the containers, builds the image again or restarts the service: `sync`, `rebuild`, `restart`, `sync+restart` and `sync+exec`, with `ignore`, `include`, `initial_sync` and `exec`. On macOS and Windows, this needs the new VM image.

### Fixed

- A container no longer ignores the signals that the caller of Bocker ignores. In a container that a script started with `bocker run -d … &`, or that `nohup` started, `trap` in a shell did nothing for SIGINT or SIGHUP, and a program without a handler did not end at them. The same holds for `exec`, health checks and `RUN` steps. On macOS and Windows, this needs the new VM image.
- `compose up` replaces a container that shares processes or memory (`pid` or `ipc`) with a container that is gone. Before, it failed to start. On macOS and Windows, this needs the new VM image.

## [0.38.0] - 2027-01-02

Most of this release brings `bocker run`, `bocker build` and the image commands closer to Docker. That can change what existing builds and scripts do: read the entries marked **Breaking** first, above all the one on `.dockerignore`.

### Changed

- **Breaking:** `.dockerignore` follows Docker's rules, not those of `.gitignore`. A pattern without `**/` is for the top folder only: `*.md` and `.env` no longer leave out `docs/a.md` and `app/.env`. Write `**/*.md` and `**/.env` to leave them out at any depth, above all for files with secrets. `!` takes files back from a folder that is left out, so `*` with `!src` works. `RUN --mount` no longer sees the files that are left out.
- **Breaking:** `bocker images` leaves out untagged images, also with `-q` and `--format`, as Docker does. Use `-a` to show them, or `--filter dangling=true` to show only them. A script that removes untagged images through `bocker images -q` needs one of the two.
- **Breaking:** `bocker images` prints the table of Docker 29: IMAGE, ID, DISK USAGE, CONTENT SIZE and EXTRA, where `U` marks an image that a container uses. It fits your terminal and has colors there, unless you set `NO_COLOR`. IDs have 12 characters. `--no-trunc`, `--digests` and `--format table` print the table with REPOSITORY and TAG. On macOS and Windows, this needs the new VM image.
- **Breaking:** `bocker build` skips the stages that the target doesn't need, as `docker build` does. They don't run and their images aren't pulled, and only the form of their instructions is checked. To build a stage for itself, such as one with tests, use `--target`. If two stages have the same name, `--target` takes the last one. On macOS and Windows, this needs the new VM image.
- **Breaking:** `bocker build` joins continued lines as Docker does. `foo\` and `bar` on the next line give `foobar`, where Bocker put a space between them, and the spaces at the start of the next line stay. Steps with continued lines run once more, because they are not in the build cache yet.
- **Breaking:** In a Dockerfile, `$1`, `$$`, `$@` and the like are empty, as in Docker. Write `\$` for a dollar sign.
- **Breaking:** A container user other than root no longer has the root group through yours: `bocker run --user 1000:1000 alpine id` shows `groups=1000`, as in Docker. The same goes for `bocker exec -u` and the `USER` of an image. Such a user can therefore no longer read files in a mounted folder that only your group may read.
- `bocker load` prints `Loaded image ID:` before the ID of an image without a tag, as Docker does.
- A container sees only its own cgroup in `/proc/self/cgroup`, as in Docker. `--cgroupns host` shows the whole path. On macOS and Windows, this needs the new VM image.
- A container on several networks uses the one with the highest `--gw-priority` for outside traffic, and of equal ones the first by name, as in Docker. Before, it was always the network from `--network`. This matters only to programs that read the default route, because every network that isn't `--internal` reaches the same hosts.
- During `--health-start-period`, health checks run every 5 seconds until the first success, as in Docker, and not at `--health-interval`. On macOS and Windows, this needs the new VM image.
- New folders that `COPY` and `ADD` make for the destination get the `--chown` and `--chmod` of the instruction, as in Docker. The next build runs all steps once more, because the build cache starts again.

### Added

- `bocker pull` and `bocker push` take `-a`/`--all-tags` for every tag of a repository, and `-q`/`--quiet`, which prints only the name of the image. On macOS and Windows, this needs the new VM image.
- `bocker push`, `bocker save` and `bocker image inspect` take `--platform`, and refuse an image for another platform. `save` takes several, separated by commas. `bocker load` accepts `-q`. On macOS and Windows, this needs the new VM image.
- `bocker run` and `bocker create` can share more, as in Docker: `--ipc`, `--pid`, `--uts`, `--cgroupns` and `--userns` take `host`, and `--ipc` and `--pid` also `container:NAME`. `--cgroup-parent` puts the container into a cgroup of yours, `--sysctl` and `--umask` set kernel settings and the permissions of new files, and `--oom-score-adj` makes the kernel end the container sooner when memory is short. On macOS and Windows, this needs the new VM image.
- `network create` has `--ip-range`, which gives containers addresses from a part of the subnet only, `--aux-address`, which keeps an address from them, and `--ipam-opt`. `network connect --gw-priority` chooses the network that a container uses for outside traffic. Docker tools can set all of them through the Engine API too. On macOS and Windows, this needs the new VM image.
- `bocker run` and `bocker create` have `--volumes-from`, which takes the volumes and binds of another container, `--device`, which adds a device of your computer, `--mac-address`, and `--volume-driver local`. On macOS and Windows, this needs the new VM image, and `--device` adds devices of the VM.
- `bocker inspect` and `bocker network inspect` show the MAC address of a container on a user-defined network. The container keeps it across restarts. On macOS and Windows, this needs the new VM image.
- `bocker run` and `bocker create` have `--log-driver json-file`, `local` or `none`, and `--log-opt max-size=10m` and `max-file=3`, which limit how much output of a container is kept. On macOS and Windows, this needs the new VM image.
- `bocker run -a stdout` shows only some of the streams of a container, and `--health-start-interval` sets how often a health check runs during the start period. On macOS and Windows, this needs the new VM image.
- `bocker run` and `bocker create` take the settings of a network with its name, as in Docker: `--network name=app,alias=db,ip=10.30.0.9,mac-address=02:42:ac:11:00:0b,gw-priority=1`. On macOS and Windows, this needs the new VM image.
- Containers have `/sys`, as in Docker: programs find their network devices in `/sys/class/net` and their limits in `/sys/fs/cgroup`. It is read-only, except with `--privileged`. Containers that you made before keep an empty `/sys`. On macOS and Windows, this needs the new VM image.
- **Heredocs in Dockerfiles:** `RUN <<EOF` runs several lines as one script, and `COPY <<EOF /file` writes a file that is in the Dockerfile itself. They work as in Docker: several in one instruction, `<<-EOF` without leading tabs, `<<"EOF"` without variables, and a script that starts with `#!`. On macOS and Windows, this needs the new VM image.
- Dockerfiles can use `# escape=` with a backtick, the `MAINTAINER` instruction, and `CMD` or `ENTRYPOINT` without arguments.
- `COPY --from` takes an image, such as `COPY --from=alpine:3.22 /etc/alpine-release /`, and pulls it if it is missing. It also takes the number of a stage that has a name. On macOS and Windows, this needs the new VM image.
- `COPY` and `ADD` take wildcards, such as `COPY *.txt /docs/`, and `--exclude=PATTERN`, which leaves out files. `COPY --parents` keeps the folders of each source, and its wildcards can use `**`. `ADD --checksum=sha256:…` checks a download before it is used. On macOS and Windows, this needs the new VM image.
- `bocker build` has more of Docker's options: `-q` prints only the image ID, `--pull` gets newer base images, `--iidfile` writes the image ID to a file, and `--add-host`, `--shm-size` and `--ulimit` set up `RUN` steps. `docker build` through Bocker's Engine API takes them too. On macOS and Windows, this needs the new VM image.
- `bocker build -f - .` reads the Dockerfile from stdin, and `bocker build -` reads a Dockerfile or a tar archive of the build context. On macOS and Windows, this needs the new VM image.
- A Dockerfile can have an ignore file of its own: `bocker build -f web.Dockerfile .` uses `web.Dockerfile.dockerignore` in place of `.dockerignore`. On macOS and Windows, this needs the new VM image.
- `COPY` and `ADD` take `--chmod` with letters, such as `--chmod=u+x,go-w`. On macOS and Windows, this needs the new VM image.
- `ADD` fetches Git repositories, such as `ADD https://github.com/OWNER/REPO.git#v1:docs /docs`, with `--keep-git-dir` and, for a commit ID, `--checksum`. This needs the `git` program. It doesn't work on macOS and Windows yet, because the VM image has no `git`.
- `ADD --unpack` unpacks an archive from a URL, and `ADD --unpack=false` copies a local one as it is. On macOS and Windows, this needs the new VM image.

### Fixed

- `bocker machine stop` on macOS says so when it waits for another `bocker` command that starts the VM or downloads its image. Before, it waited without a word.
- On macOS, a data folder that vfkit can't use, for example one with an accented letter in its path, now gets an error that names the folder and says to set `BOCKER_HOME`. Before, the VM could not start, and the error did not say why. The new error comes before the download of the VM image.
- `docker push` and `docker pull` with `bocker registry serve` over HTTP no longer wait 10 seconds on each try. Docker tries HTTPS first, and the registry now answers at once that it uses HTTP.
- `bocker run --rm` removes its container also when the command itself is gone first: after three times Ctrl+C, when its terminal closes, or when it is killed. Without `--rm`, `bocker ps` and `bocker wait` then show the exit status. Before, the container stayed without one.
- Three times Ctrl+C or `SIGTERM` also ends a `bocker run -it`, `start -ai` or `attach` whose container ignores them, as in Docker. The container goes on.
- `bocker events` shows `kill`, `stop` and `die` of a container in Docker's order, `stop` just before `die`, and no longer loses `die`, `stop` or a network's `disconnect` when the container is removed right after its end. A renamed container keeps its events.
- A volume or bind at a folder, and another inside that folder, both work, in any order of the options. Before, the folder could hide the other one. On macOS and Windows, this needs the new VM image.
- `bocker build` finds an unknown instruction before it runs anything, and takes `RUN [ -e /file ] && command` as a shell command.
- `COPY` reads through links: `COPY --from=STAGE /lib/file` works when `/lib` is a link, a source that is a link gives the file or folder behind it, and a destination that is a link to a folder stays a link.
- `COPY --chmod=644` of a folder no longer fails.
- `ADD --chmod` no longer changes the files that it unpacks from an archive, as in Docker.
- A build no longer fails when a file or folder is closed to its owner, for example after `RUN chmod 000 /file` or `COPY --chmod=000`. On macOS and Windows, this needs the new VM image.
- **Copy report** on the Diagnostics page of `bocker ui` can be pressed only when the report is there. Before, it could copy an empty report and say "Copied".

## [0.37.0] - 2027-01-01

Most of this release brings `bocker` closer to the `docker` command. That can break scripts: read the entries marked **Breaking** first.

### Changed

- **Breaking:** exit statuses are now those of Docker, so a script that checks for Bocker's old ones needs a change:
  - `run` and `exec` return 127 for a program that isn't there and 126 for one that can't run, in place of 255. `exec` also returns 127 for a directory that isn't there. The error says which program it is, also with `-d`.
  - Commands return 1 in place of 125 when they fail. Only `run` and `workspace` still return 125, which tells a failure of Bocker from one of your program.
  - A wrong option returns 125, and a missing argument or an unknown command returns 1. Both were 2. In `compose`, all of them return 1.
  - `bocker`, `bocker container`, `bocker image` and the other groups alone show their help and return 0, not 2.
  - `rm -f` of a container that doesn't exist returns 0 and prints nothing. `volume rm -f` prints the name also when there is no such volume.
  - On macOS and Windows, this needs the new VM image.
- **Breaking:** `bocker run -d` and `bocker create` print the full ID of the container, as Docker does, not its name. Scripts that use the output as an argument still work. Scripts that compare it with a name need `bocker ps` or `bocker inspect`. On macOS and Windows, this needs the new VM image.
- **Breaking:** `-h` after `bocker run`, `bocker create` and `bocker workspace` is the host name, as in Docker. Use `--help` for the help.
- **Breaking:** `bocker run` and `bocker start -a` without a terminal pass Ctrl+C and other signals on to the container once, then show its last output and return its exit status, as Docker does. Before, the command ended at once, and a SIGTERM did not reach the container. A container that ignores the signal keeps the command running: press Ctrl+C three times to leave. `--sig-proxy=false` turns this off. Programs in such a container no longer see your terminal as their output, so some print without colors; `-t` gives them one.
- **Breaking:** `bocker run -it` and `bocker exec -it` stop with an error and status 1 when their input is not a terminal, as in Docker, for example in a script or a CI job. Leave out `-t` there.
- A container without `--name` gets two words, such as `dreamy_saha`, in place of `container-A9n7gt`.
- `bocker inspect` and `bocker commit` leave out a `HOME` that nobody set, as Docker does.
- `/etc/hostname` in a container has its host name, if the image has an `/etc` folder. `bocker diff` and `bocker commit` no longer list the empty files that the runtime makes for it, `/etc/hosts` and `/etc/resolv.conf`.
- `bocker ps` puts single quotes around an argument with spaces, as Docker does: `"sh -c 'echo a; …"`.
- `network inspect` and `volume inspect` of an unknown name print the others, or `[]`, before the error, and exit with status 1 in place of 125, as Docker does.
- Tables have the column widths of Docker: at least 10 characters.

### Added

- **CLI reference** in the menu of `bocker ui` opens a page with the help of every command, a search box and recorded terminal sessions, in a new tab. It is part of Bocker, so it also works offline.
- **Diagnostics** in the menu of `bocker ui` shows a report for when something doesn't work: what `bocker info` prints, and the versions of Bocker, your system and your browser. **Copy report** copies it, ready to paste on GitHub. The name and ID of your computer and your user name in paths are hidden until you show them. The report also works while the Bocker VM is stopped, and the page says when the VM still has an older Bocker than your computer.
- The version of Bocker stands beside its name at the top of `bocker ui`. Press it to open Diagnostics.
- The `container` and `image` groups have all of Docker's commands: `container create`, `run`, `exec`, `logs` and `port`, and `image build` and `load`, do the same as their short forms. `bocker -v` prints the version, as in Docker, and `-V` still does too. On macOS and Windows, the new forms need the new VM image.
- `bocker exec` has the other options of Docker: `-d` runs the command in the background, `-e` and `--env-file` set variables, `-w` sets the directory, `--privileged` gives every capability, and `--detach-keys` changes the keys that leave a terminal. On macOS and Windows, this needs the new VM image.
- Press Ctrl+P and then Ctrl+Q in `bocker exec -it` to leave the command running, as in Docker. The command also goes on when your terminal closes. Through the Engine API, `docker exec --privileged` works too.
- `bocker logs` has the other options of Docker: `-n` or `--tail` shows the last lines, `--since` and `--until` choose lines by their time, `-t` shows the time of each line, and `--details` is accepted. `docker logs` takes them through the Engine API too. Output from before this version has no time: `-t` shows the year 1 for it. On macOS and Windows, this needs the new VM image.
- `bocker logs` also shows the output of containers that ran in the foreground, and prints nothing, without an error, for a container that never ran.
- `bocker run` and `bocker create` have more options of Docker: `-h`/`--hostname` and `--domainname` set the names inside the container, `--cidfile` writes the ID to a file, `--annotation` gives the runtime extra data, and `-q` hides the line about a pulled image. `--rm` also works with `run -d` and with `create`. On macOS and Windows, this needs the new VM image.
- Containers have the variable `HOSTNAME`, and `TERM=xterm` with `-t`, as in Docker. Your own value for them wins.
- `network inspect` and `volume inspect` take `-f`/`--format`, with a Go template or `json`. `network inspect` also accepts `-v`. On macOS and Windows, this needs the new VM image.
- `bocker search --format json` prints one JSON object for each result. On macOS and Windows, this needs the new VM image.

### Fixed

- Templates print lists and maps as Docker does: `{{.Config.Cmd}}` gives `[sh -c x]`, not `[String("sh"), String("-c"), String("x")]`. `len` counts the keys of a map, and `printf` knows lists, `%q` and `%%`.
- `\t` and `\n` in the `--format` of `images`, `history`, `volume ls`, `network ls`, `search` and `stats` are a tab and a line end, also without `table`. An empty `--format` gives the table.
- `bocker events --format '{{.Actor.Attributes.name}}'` no longer stops at an event without that attribute.
- `bocker ps` no longer fails when a container is removed at the same moment, and `bocker wait` gives the exit status of a `--rm` container that is already gone.
- `bocker ui` starts when `BOCKER_HOST` names the Bocker VM of your computer, for example in `~/.zshrc`. Before, it refused every value. If `BOCKER_HOST` names another Bocker, whose containers the page can't show, the error says which one and what to do.
- With several `label` filters, `bocker ps`, `bocker events` and the lists of the Engine API show only what has all the labels, as Docker does. Before, one label was enough, so `docker compose exec` could run a command in the container of another service. On macOS and Windows, this needs the new VM image.

## [0.36.0] - 2027-01-01

### Added

- `bocker ui` and the registry dashboard have five themes to choose from: **Lights Out**, now the default, in the black and blue of the banners, **Lights Out Green**, the same in the lime green of Evergreen, **Lights Out Mint**, the same in a soft mint green, **Evergreen**, the look that they had, and **Panes**, after terminal dashboards. Each has light and dark colors, and the logo and the name keep their shape and their place in all of them. The page fades when you switch, unless your system asks for less motion. In `bocker ui`, Panes also has keyboard shortcuts, and shows the command that does the same in a terminal.
- **High contrast**, a switch in the settings of `bocker ui` and the registry dashboard, works in every theme. It draws a thin line around every part and makes text stronger. Until you choose, it follows your system. A slider for the amount of contrast works with it off or on.
- **VM shell matches the app:** it has the colors of your theme, light or dark, and fills the window. Its menu also offers **Always dark**, the other terminal themes and your own. Logs and commands now have the same background as the other panels. If you never chose a terminal theme, yours changes from `Bocker` to `Match the app`. The reds and blues of `Bocker` are easier to read.
- **A menu that folds:** in `bocker ui`, a button turns the list of sections into a strip of icons, and your browser remembers it. In Panes, the key is `m`.
- **Brightness of the light page**, a slider in the settings of `bocker ui` and the registry dashboard, makes light mode less bright in every theme. Buttons, highlights and the logo settle with the page and keep their color, and text and lines stay readable.
- **A new sign-in for My registry** in `bocker ui`: one calm card, with the address of your registry. If you forgot your password, **Forgot it?** sets a new one there. An eye in the password fields shows or hides what you type. **How to add an account** opens the steps beside the form, and a setting moves that button to the corner of the card or the top of the page. The page for a registry that isn't running has the same look.
- `bocker registry user password NAME --password-stdin` sets a new password for an account that exists. A mistyped name gives an error, where `user add` makes another account. On macOS and Windows, this needs the new VM image.
- **HTTPS for a registry on your own computer.** `bocker registry https setup` makes a certificate for `localhost`, `127.0.0.1` and `::1`, and adds it to the certificates that your computer trusts after you agree. `bocker registry serve --https` uses it. `bocker registry https status` shows what trusts it, and `bocker registry https remove` undoes everything. HTTP stays the default. On macOS and Windows, this needs the new VM image.
- **My registry** in `bocker ui` shows a registry that runs with `--https`, and its commands leave out `--insecure-registry`.
- `bocker login` saves the password in the credential store of your system: the macOS keychain, the Windows Credential Manager, or the Secret Service of a Linux desktop. Docker's own logins stay as they are. Logins that you saved before keep working; log in again to move one out of the readable file. On macOS and Windows, this needs the new VM image.
- `BOCKER_CREDENTIAL_STORE=file` makes `bocker login` save to `registry-auth.json` in Bocker's data folder, as before.
- The list of sections in `bocker ui` shows how many containers, images, volumes and networks there are.
- `bocker build` warns before a `COPY` or `ADD` reads 1 GB or more from the build context. The warning gives the size and names the largest part, which you can list in `.dockerignore` if the image doesn't need it. On macOS and Windows, this needs the new VM image.

### Changed

- `bocker login` warns before it saves a password as readable text, which now happens only when there is no credential store to use. It fails when the store refuses, for example because it is locked.

### Fixed

- The mark of a stopped or paused container in `bocker ui` has its color again.
- `bocker build` copies files that are mostly empty space, such as disk images of virtual machines. Before, `COPY` failed on Linux with `unsupported layer entry`, and a `RUN` step that left such a file could give an image that lacked other files. As with Docker, these files take their full size in the image. On macOS and Windows, this needs the new VM image.
- **VM shell** in `bocker ui` says how to update the VM when that still runs a Bocker from before 0.35.0. Before, the terminal showed `unrecognized subcommand 'internal-shell'`. An update of Bocker doesn't restart a VM that runs. This needs no new VM image.

## [0.35.0] - 2026-12-31

### Added

- `bocker ui` opens a browser interface for your containers, images, volumes and networks, at `http://127.0.0.1:7070`. You can run, start, stop and delete containers, follow their logs, pull images, search Docker Hub, see and delete the images in your local registry, and on macOS and Windows start and stop the Bocker VM.
  - The page works only for you: every request needs a key that only the opened page has. Other computers, users and websites are refused.
  - A container that you run from the page gets none of your folders unless you pick them. Sharing your whole home folder needs a separate confirmation.
  - On macOS and Windows, **VM shell** opens a shell inside the Bocker VM, as its user `bocker`. It can reach your home folder or Windows drives, so it asks first. Choose its colors from seven themes, or make your own on the page or in `terminal.json`.
  - It opens on a dashboard that shows whether the Bocker VM runs, with a button to start or stop it. Closing the page leaves the VM running.
  - `--json` prints the address for another program, and `--exit-with-stdin` ends the interface with that program.
  - It has a light and a dark theme, and follows your system until you choose. Switch with the button at the top, or in the settings behind the gear. The dashboard of `bocker registry serve` has the same.
  - `--port` or `BOCKER_UI_PORT` changes the port. `--no-open` prints the address instead of opening the browser.

### Fixed

- `bocker system service` ends a log or event stream when its client closes the connection. Before, a stream with no new output kept a thread until the next line.
- On macOS, a connection that ends at the wrong moment no longer stays open in the background. It happened to about one in 2,000 connections in a stress test: a thread and a socket of the port forwarder stayed in use, or a Docker client of `bocker system service` could wait for the end of a stream. This needs no new VM image.

## [0.34.0] - 2026-12-31

### Changed

- `images`, `image ls`, `history`, `top` and `compose ps` align their columns with spaces, as `ps` does. Before, a tab separated the columns, so long names pushed them out of line. **Scripts that split this output at tabs need a change:** use `--quiet` or `--format` with `images` and `history`, and split at spaces for the others.

### Fixed

- The help of `run`, `create` and `workspace` describes every option. `--rm`, `-d`, `--name`, `-t`, `-e`, `-w`, `--entrypoint` and others had no description.
- `bocker build` without the folder to build from now says what `<CONTEXT>` is, and suggests adding `.` for the current folder. On macOS and Windows, this needs the new VM image.
- `bocker build` reads a Dockerfile that starts with a UTF-8 byte order mark, as some Windows editors write it. Before, it failed with `Dockerfile must start with FROM`. On macOS and Windows, this needs the new VM image.
- Build steps can look up host names with `bocker build --network host`. Before, they got no `/etc/resolv.conf`, so package installs such as `npm ci`, `uv sync` and `apk add` failed unless the image had its own. On macOS and Windows, this needs the new VM image.
- On macOS, `bocker machine stop` shuts the VM down in a few seconds instead of cutting its power after 30. Containers get their stop signal and their stop timeout first, and the VM's disk is unmounted. Before, the VM ignored the request to stop, so containers ended as in a crash and could lose their last writes. If the VM still doesn't shut down in time, `machine stop` now says that it cut the power. This needs the new VM image, so the first stop after the update, of a VM that an older Bocker started, still takes 30 seconds.
- On macOS, interactive containers follow the size of the terminal window. Before, `run -it`, `start -ai`, `exec -it` and `attach` kept the size that the window had when they started.
- `bocker stop` and `bocker kill` work on a container that is being removed at that moment, for example because it was started with `--rm`. Before, they could fail with `read runtime state ... No such file or directory`, or wait until their timeout and then fail. On macOS and Windows, this needs the new VM image.

## [0.33.1] - 2026-12-30

### Added

- Each of the 13 `@bocker/*` packages includes its own `CHANGELOG.md`, with every version since 0.30.0. It lists what changed in that package, and links to Bocker's changelog for the rest.

### Changed

- The VM images contain `musl` 1.2.5-r14 instead of 1.2.5-r13. Alpine Linux no longer offers the old version, so the images could not be built with it.

### Fixed

- Output in interactive containers no longer moves right with each line. This affected `run -it`, `start -ai`, `attach`, `compose run` and `docker run -it` on macOS, Windows and Linux. As with Docker, the output and logs of a container with a terminal (`-t`) now end each line with `\r\n`. On macOS and Windows, the fix needs the new VM image.
- Programs that turn off newline conversion in a terminal opened with `exec -it` now get their output unchanged.
- On macOS, many quick connections to a published port could stop the Bocker VM from answering until it was restarted. Published ports and commands now share one lasting connection to the VM, so a burst no longer overloads vfkit. This needs the new VM image: after the update, run `bocker machine stop`. The next command starts the new VM.
- On a slow or busy machine, `bocker run` with `--network` could fail with "process … is not in the network namespace of container …". Bocker now gives a container up to five seconds to run its program, and accepts one that is slow to exit. On macOS and Windows, the fix needs the new VM image.
- On macOS, the port forwarder ends when its VM is gone, even if another program now has the VM's process ID.
- Ctrl+C on `bocker compose up` and other commands started through npm waits until Bocker has finished stopping. Before, the prompt came back while containers were still stopping.
- The README banners of the VM image packages (`@bocker/vm-*`) no longer set `BOCKER_VM_IMAGE_SOURCE_TYPE=npm`. Since 0.33.0, Bocker uses an installed VM image package by itself.

## [0.33.0] - 2026-12-28

### Added

- Desktop clients automatically use an installed VM image package. Select `BOCKER_VM_IMAGE_SOURCE_TYPE=download` or `default` to use the release server. Use `bocker machine fetch --force` to refresh verified files from the selected source.
- `bocker compose up` works without `-d`: it shows the output of the services and stops them on Ctrl+C. `--abort-on-container-exit`, `--abort-on-container-failure`, `--exit-code-from`, `--attach`, `--attach-dependencies`, `--no-attach`, `--no-log-prefix` and `--timeout` work as in Docker.
- `bocker compose run`, `exec`, `stop` and `restart`.
- Compose merges several files: repeat `-f`, or list them in `COMPOSE_FILE`. Override files such as `compose.override.yml` are found by themselves, and `!reset` and `!override` work.
- `bocker build` caches layers: a step runs again only when its files, settings or an earlier step changed, and a build in which nothing changed gives the same image at once. `--no-cache` runs every step. The cache keeps the changes of each step, up to 10 GB. `bocker builder prune`, `docker system df` and `docker system prune` cover it, and Compose builds and `DOCKER_BUILDKIT=0 docker build` use it too.
- `bocker events` and `docker events` also show networks (`create`, `connect`, `disconnect`, `destroy`, `prune`), volumes (`create`, `mount`, `unmount`, `destroy`, `prune`) and commands run with `exec` (`exec_create`, `exec_start`, `exec_die`), with Docker's attributes and order. The `network` and `volume` filters work, and `container`, `network` and `volume` match the start of an ID or name, as in Docker.
- `bocker version` shows the versions of the client and the engine. On macOS and Windows, the client is the program on your computer and the engine is the one in the Bocker VM.
- `bocker info` (also `bocker system info`) shows the engine's settings and what the store holds.
- `bocker system df` shows the disk space that images, containers, volumes and build caches use. `-v` lists each object.
- `bocker system prune` removes stopped containers, unused networks, dangling images and unused build cache in one command. `-a` includes tagged images that no container uses, and `--volumes` includes unused anonymous volumes.
- `bocker run --init` and `bocker create --init` start a small init process in the container. It forwards signals and cleans up finished child processes. The Engine API accepts `HostConfig.Init`.
- `bocker inspect` also finds images, networks and volumes, and takes `--type` and `--size`. `bocker image inspect` takes several names and `--format`.
- Every npm package includes `SECURITY.md`, which tells you how to report a vulnerability privately. The READMEs link to a new [contributing guide](https://github.com/sugatoray/bocker/blob/master/CONTRIBUTING.md): report bugs and gaps in [GitHub Discussions](https://github.com/sugatoray/bocker/discussions).

### Changed

- Without `-f`, Compose also looks for its file in the parent folders, and prefers `docker-compose.yml` to `docker-compose.yaml`, as Docker does.
- `bocker compose up` builds and pulls all images before it starts the first container.
- **`bocker inspect` and `bocker image inspect` print Docker's layout.** Scripts and templates that use Bocker's earlier names need a change: for example, `{{.container.name}}` is now `{{.Name}}` (with a leading `/`), `{{.state.status}}` is `{{.State.Status}}` (a stopped container is `exited`), `restart_count` is `RestartCount`, `health` is `State.Health`, and an image's `repo_digests` is `RepoDigests`. `image inspect` now prints an array, and exits with 1 for a missing image (it was 125).
- Containers in the Engine API show more of the options they were created with, such as `Binds`, `CapAdd`, `Privileged`, `Dns` and `Healthcheck`. `Config.User` is the user you gave.
- Containers start with seven of Docker's default capabilities: `CHOWN`, `DAC_OVERRIDE`, `FOWNER`, `KILL`, `NET_BIND_SERVICE`, `SETGID` and `SETUID`. They also get the user's subordinate IDs where the host has them. So images that listen on port 80, take over folders and switch users, such as nginx, Apache and Redis, run without extra flags. `--cap-drop ALL` gives the earlier defaults. Existing containers and `RUN` steps keep the old user mapping; `RUN` steps get only `NET_BIND_SERVICE`.
- Non-root container users can listen on ports below 1024, as in Docker, except with `--network host` or `--cap-drop NET_BIND_SERVICE`.

### Fixed

- macOS reuses the VM's port forwarder and checks the guest agent before reporting successful startup.
- On macOS, Bocker connects to the VM agent, Engine API and BuildKit through vfkit. Previously the VM booted but startup timed out after 120 seconds.
- On macOS and Windows, `bocker --help` lists VM commands even when the VM is stopped.
- On macOS, the end of a connection reaches the VM: a server behind a published port sees that its client finished, and `docker run -i` through `bocker system service` ends when its input ends. Connections that nobody uses no longer collect in the VM, where about 450 of them could stop the guest agent.
- On macOS, `bocker machine stop`, `rm --force` and `start` no longer mistake another process for the VM after a crash or a restart of the Mac. Before, `stop` could kill that process.
- On macOS, a command waits for a VM that is still booting or busy, up to its start timeout, and commands no longer queue behind each other meanwhile.
- When the installed VM image package has another version than Bocker, the error says how to update it or how to download the image instead.
- `bocker run -it` with a command that ends at once no longer fails with "No such device or address".
- `bocker build` stores a file with several names (hard links) once in the image, and `COPY` keeps such links. Before, each name got a full copy: one `COPY` onto `busybox:1.37` made an image of 417 MB. Build your images again to make them smaller.
- Images keep the setuid, setgid and sticky bits of their files. Before, unpacking a layer dropped them. Programs still gain rights from a setuid bit only with `--security-opt no-new-privileges=false`.
- Images with files inside a directory that is closed to writing (mode 0555) can be imported, started and removed without root. Before, they failed with `Permission denied`.
- Input that a client sends while a container starts, as with `docker run -i` through the Engine API, always reaches the container. Before, it was sometimes lost, and the container then waited for its end forever.
- `docker system df` through the Engine API counts layers that several images share once. It could show more reclaimable space than the images use.
- `docker system prune --filter label=…` through the Engine API no longer fails at the build cache, after it has already removed containers.
- Health check results in the Engine API use Docker's field names, so Docker clients show their exit codes.
- On macOS and Windows, a host path after `history -H` or `commit --pause` is translated for the VM.
- Containers with published ports start on user-defined networks, in Compose projects and with `--user`. With subordinate user IDs, as in the Bocker VM, they failed with "loopback setup requires a rootless user namespace".
- `bocker exec` and health checks work in containers that run as another user (`--user`, or the image's `USER`). They failed with "Permission Denied: /proc/PID/ns".
- Restart policies apply to a container that exits before its start is done. It ran only once.
- A container on a user-defined network that exits at once no longer fails now and then with "is not in the network namespace".
- `bocker rm -f` and other commands no longer fail with "failed to parse container state file". Two youki processes could write the file at the same time; `scripts/youki-state-file.patch` prevents it.
- A container without a network or published ports can reach its own `127.0.0.1`, so health checks on it work. Its loopback interface was down.
- `--group-add`, and users that belong to extra groups in the image, work with the bundled youki. It refused such containers.
- `bocker rm` and `volume rm` delete files that belong to other container users. They failed with "Permission denied".

### Upgrading

- On Windows, a `bocker` WSL distribution from an earlier version stays in use after an update. Save the images that you want to keep (`bocker save`), then run `bocker machine rm --force`. This deletes the images, containers and volumes in it. The next command imports the new version.
- If you installed a `@bocker/vm-<platform>` package, update it together with Bocker.
- `bocker inspect` and `bocker image inspect` print another layout. Change scripts and `--format` templates that read them. See **Changed**.

## [0.32.0] - 2026-12-28

### Added

- `bocker ps` takes `--filter` (the keys of the Engine API), `--format`, `-n`/`--last`, `-l`/`--latest` and `-s`/`--size`. `bocker inspect` takes `--format` with a Go template or `json`.
- `bocker images --digests` and `bocker image inspect` show the digests that registries gave at pull and push.
- `bocker rmi` and `bocker image rm` take `-f`/`--force`.
- Compose files can use variables (`$NAME`, `${NAME}`, and the `:-`, `-`, `:?`, `?`, `:+` and `+` forms), from the shell, `.env` or `--env-file`. `COMPOSE_FILE`, `COMPOSE_PROJECT_NAME` and `COMPOSE_PROFILES` work, and services take `env_file`.
- `bocker compose up` waits for `depends_on` conditions (`service_healthy` and `service_completed_successfully`), and honours `required: false`.
- Compose profiles: `profiles` on a service, and `--profile`.
- Compose files can share settings with YAML merge keys (`<<: *common`, or a list), and can have `x-` extension fields.
- `GET /containers/json` honours `limit`, so `docker ps -n` and `docker ps -l` work with Bocker's Engine API.
- On a host without cgroup v2, a failed container start, `bocker buildkit start`, `bocker buildkit info` and the Engine API's `/info` say that Bocker needs it.

### Changed

- **`bocker rmi` refuses to remove an image that a container uses**, as Docker does. `--force` removes it when the container is stopped. A running container's image is always kept. An image ID with several tags also needs `--force`. When a removal fails, the exit status is now 1 (it was 125).
- `bocker ps` lists the newest container first, and exits with 1 when it fails (it was 125).
- `$` in a Compose file now starts a variable. Write `$$` for a literal dollar sign. `bocker compose config` prints it that way too.
- A name in a Compose service's `environment` that has no value anywhere now removes the image's value, as in Docker.

### Security

- A symlink to `/proc` in a shared volume, or one that a container left for its next start, could make a mounted folder replace the container's `/proc`. The container now fails to start with an error. The fix is a patch from youki 0.9.0 on Bocker's youki 0.8.0.

### Fixed

- A restarted container no longer shows the health status of its last run.
- An attached container that finished while its input was still arriving could lose its last output and exit status with a "Broken pipe" error.
- `bocker rm` no longer fails with "Directory not empty" when another command, such as `bocker stop`, uses the container at the same moment.

## [0.31.0] - 2026-12-28

### Added

- Each npm package's README opens with a banner showing what the package is for, how to install it and a short CLI demo.

### Changed

- Updated the installation examples for all 14 npm packages. The launcher now explains platform selection, VM image verification and installing from local tarballs.

## [0.30.0] - 2026-12-27

### Added

- Every package names its author, homepage, issue tracker and repository, laid out as in `@sugatoray-ai/aiskills`: `author` is `Sugato Ray (https://github.com/sugatoray)`, `homepage` and `bugs` point at [sugatoray/bocker](https://github.com/sugatoray/bocker), and `repository` gives each package's own folder as its `directory`, so npm links to it. `scripts/sync-platform-packages.cjs` copies them into the `@bocker/*` packages.
- Every npm package with binaries now carries the licence texts of everything compiled into them in `licenses/`, and `THIRD_PARTY.md` links both those packaged files and their sources. `scripts/licenses.py` downloads them during the build: the Rust crates (from crates.io) and Rust's standard library in `bocker` and youki, libseccomp's licence checked against a pinned digest, the Go modules in vfkit, `buildkitd`, `buildctl` and `rootlesskit` (checked against the sums each binary records, or from `vendor/` in BuildKit's pinned source archive) with Go's standard library, the runtime code zig links into the Windows builds, and every Alpine package in the VM image (from the guest source bundle). Each `licenses/<binary>/README.md` lists every component with its licence, source and packaged files. The VM image also carries them in `/usr/share/licenses/bocker-guest/`, and the VM packages add a written offer of the sources.
- The packages are licensed under Apache-2.0, the repository's licence: `@sugatoray-ai/bocker` and the six `@bocker/<platform>` packages said `UNLICENSED`. Every package folder now carries a copy of the repository's `LICENSE`, which `scripts/sync-platform-packages.cjs` keeps in step (`--check` reports a stale copy) and the prepack check requires. The VM image packages keep `SEE LICENSE IN THIRD_PARTY.md`, since the images hold GPL and other licences.
- `@sugatoray-ai/bocker` sets `publishConfig.access` to `public`, so `npm publish` makes it public like the `@bocker/*` packages; the prepack check refuses a launcher without it.
- Staging refuses an npm package over 150 MB, below the sizes the npm registry rejects; `BOCKER_PACKAGE_SIZE_LIMIT` overrides the limit.

- VM image packages for networks that block GitHub: `@bocker/vm-darwin-arm64`, `-darwin-x64`, `-win32-x64` and `-win32-arm64` carry the VM image files each platform's driver boots from, with the image's `manifest.json` and licence notes. People install them on request. With `BOCKER_VM_IMAGE_SOURCE_TYPE=npm`, `bocker machine fetch` (and the first VM start) copies the files from the installed package, which the launcher passes as `BOCKER_VM_IMAGE_PACKAGE_PATH`, checks them against the same pins and downloads nothing; a missing package is an error that names it. Unset, `default` and `download` keep downloading from `BOCKER_VM_IMAGE_URL` or GitHub Releases. `scripts/stage-vm-package.cjs` stages each package from `scripts/build-guest.sh`'s output, and the `Bocker VM image release` workflow packs all four.

- VM image releases: `scripts/guest-release.py` lists the Alpine packages in both VM images, bundles their corresponding sources into `bocker-vm-sources.tar` (each package's aports directory at the commit that built it and the source archives its APKBUILD names, checked against its sha512sums, plus libseccomp, which youki links), and assembles the release assets `bocker machine fetch` downloads, printing the manifest pins for the macOS and Windows clients. The `Bocker VM image release` workflow runs it all by hand after booting both images, and creates a draft release only when asked. Nothing is published yet.

- UDP ports on macOS: published UDP ports (`-p 5353:53/udp`) open on the Mac too. The forwarder finds the guest's UDP listeners alongside its TCP ones and gives each client address its own flow to the guest, closed after 90 idle seconds as Docker's userland proxy does; `machine status` lists them as `ADDRESS/udp`.

- Docker tools under WSL: on Windows, `bocker system service` and `bocker buildkit serve` serve the named pipes `npipe:////./pipe/bocker_engine` and `npipe:////./pipe/bocker_buildkit`, and each connection runs the guest's `wsl-relay` through `wsl.exe`. The relay (`bocker internal-relay`) starts the guest's Engine API or BuildKit service once and carries the connection; Engine API requests go through the same forwarder as on macOS, so `C:\...` paths in `-v`, `--mount` and volume devices become `/mnt/c/...`. The service fails at start when the guest's service doesn't come up.

- Bocker for Windows on Arm: npm installs `@bocker/win32-arm64` there, the client built for `aarch64-pc-windows-gnullvm` (only Windows system DLLs and the Universal CRT), which runs the arm64 Bocker VM under WSL2. `scripts/build-desktop.sh win32-arm64` cross-builds it with cargo-zigbuild, and CI builds, checks and packs it (it hasn't run on Arm Windows yet).

- Bocker for macOS and Windows: npm installs `@bocker/darwin-arm64`, `-darwin-x64` or `-win32-x64` beside the main package. These hold the Bocker client, which runs every container command in the Bocker VM; the macOS packages also carry vfkit v0.6.4 (Apache-2.0, pinned by SHA-256 in `scripts/vfkit.pins`), and Windows reaches the VM through WSL2, with the terminal (raw input, Ctrl+C, resizing) passed through from the Windows console. The client build leaves out the Linux engine (the default `engine` feature applies only to Linux targets; `--no-default-features` builds the client on Linux for tests) and rewrites host paths with the full CLI's grammar, kept in `src/cli.json`. `scripts/build-desktop.sh darwin-arm64|darwin-x64|win32-x64` builds a package's files (macOS only on a Mac; Windows with cargo-zigbuild), and the launcher's message for Windows on Arm suggests WSL2 until it has a package. CI builds and tests on Linux, macOS (arm64 and Intel) and Windows, and installs the packed tarballs there.

- On macOS, published TCP ports open on the Mac: a forwarder beside the Bocker VM opens each TCP port the VM listens on at loopback or every address, at the same address and port, relays connections through the guest agent, and closes it when the VM stops listening. `bocker machine status` lists them. UDP isn't forwarded yet.

- On macOS and Windows, `bocker` commands run in the Bocker VM by themselves, starting it when needed (one start for concurrent commands; progress on standard error). The home folder (vfkit) or each Windows drive (WSL, at `/mnt/<drive>`) is shared, `BOCKER_SHARES` overrides it, and `system service` and `buildkit serve` forward to the vfkit VM's sockets by default. Under WSL, Docker tools still need `--forward`. Folders the machine creates are private (0700).

- `bocker machine start`, `stop`, `status` and `rm` manage the Bocker VM on Windows through WSL2. `start` imports the guest's root filesystem once as the WSL distribution `bocker`, sets up cgroup v2 for rootless containers in it, and waits until a command runs. `BOCKER_HOST=wsl://bocker` runs each command through `wsl.exe`, with the bridge protocol on the guest agent's standard input and output (`bocker guest-agent --stdio`), so input, output and exit status pass as over vsock. `stop` terminates the distribution, `rm [--force]` unregisters it and keeps the downloaded image. CPUs, memory and disk size come from `%UserProfile%\.wslconfig`, so `start` refuses `--cpus`, `--memory` and `--disk-size` there. wsl.exe is found through `BOCKER_WSL_PATH`, `PATH` or System32.

- `bocker machine start`, `stop`, `status` and `rm` manage the Bocker VM on macOS through vfkit (Virtualization.framework). `start` fetches the VM image, creates a sparse data disk once (`--disk-size`, default 64 GiB), and boots the kernel and initramfs with `--cpus` and `--memory` (default half the CPUs and 4096 MiB, remembered for later starts), the home folder shared with virtiofs, NAT networking, and the guest's agent, Engine API and BuildKit vsock ports as Unix sockets in the machine folder. It waits until the agent really answers (`BOCKER_MACHINE_START_TIMEOUT`, 120 s), and reports vfkit's own error if it exits. `stop` asks vfkit to stop the VM, then forces it after `BOCKER_MACHINE_STOP_TIMEOUT` (30 s). `rm` keeps the downloaded image. vfkit is found through `BOCKER_VFKIT_PATH`, beside `bocker`, or on `PATH`. A home folder whose path has a space or comma can't be shared yet.

- `bocker machine fetch` downloads the VM image for the Bocker VM on macOS and Windows (phases 4 and 5 of the desktop design): the kernel and initramfs for vfkit on macOS, the root filesystem for WSL2 on Windows. The build pins the SHA-256 of the image's `manifest.json` (`BOCKER_VM_IMAGE_SHA256` overrides it), the manifest must name this Bocker's version and the machine's platform, and every file is checked against the manifest's size and SHA-256 before it is kept in `machine/guest/`. Cached files are checked and reused. `BOCKER_VM_IMAGE_URL` names a mirror; `BOCKER_MACHINE_DRIVER=vfkit|wsl` picks the driver. On Linux, `bocker machine` says that there is no machine to manage.

- Compose volumes read `driver` and `driver_opts`. `bocker compose up` creates a volume declared with `driver_opts: {type: none, o: bind, device: /PATH}` (and `driver: local` or no driver) as a host folder, as `docker compose` does. Other drivers and options fail at load with the volume's name and the supported form. When an existing project volume has other options, `up` refuses and says to remove it (`bocker compose down --volumes` or `bocker volume rm`) rather than asking to recreate it as Docker Compose does; see `meta/DOCKER_DEVIATION.md`. `down --volumes` removes the volume and leaves the folder.

- Volume options at container create. `--mount type=volume,…,volume-driver=local,volume-opt=type=none,volume-opt=o=bind,volume-opt=device=/PATH` (and `VolumeOptions.DriverConfig` in `POST /containers/create`, so `docker run --mount …volume-opt=…`) creates the volume as a host folder when the mount creates it, named or anonymous; an existing volume keeps its own options, as in Docker. The options are checked as `volume create -o` checks them, `volume-driver` takes only `local`, both are refused on bind and tmpfs mounts, and `VolumeOptions.NoCopy` maps to `volume-nocopy`. An option value with a comma gets 400 from the API, because a `--mount` field can't carry it. Through the Bocker VM, the forwarder and the command bridge rewrite the `device` option through `BOCKER_SHARES`.

- Host-folder volumes. `bocker volume create --opt type=none --opt o=bind --opt device=/PATH NAME` (and `POST /volumes/create` with those `DriverOpts`, so `docker volume create` and Compose v2 `driver_opts` through `bocker system service`) makes a volume that mounts `/PATH` wherever it is used, as Docker's local driver binds it. `volume inspect` shows the options; an empty folder is filled from the image path it covers, as an empty volume is; a missing folder fails where the volume is mounted (`mount volume NAME: device PATH: No such file or directory`); and removing the volume leaves the folder. Other types and options are refused with `only host-folder volumes are supported: --opt type=none --opt o=bind --opt device=/PATH`, `invalid option key: "KEY"` or `volume device must be an absolute path`. Through the Bocker VM, the forwarder rewrites `DriverOpts.device` through `BOCKER_SHARES` (refusing an unshared folder with `Mounts denied`) and shows host paths in volume documents and volume mounts, and the command bridge rewrites `-o device=PATH`.

- `docker inspect` and `docker ps` through the VM forwarder show host paths. With `BOCKER_SHARES` set, `bocker system service --forward` maps bind sources in `GET /containers/{id}/json` and `GET /containers/json` (the `Mounts` list, and `HostConfig.Binds`/`Mounts` where present) back from the guest's paths to the host's, longest share first, Windows drive paths included, so `docker inspect`, Compose and dev-container tools see the folders you gave. Paths outside every share, such as the guest's Docker socket, and error replies pass unchanged.

- BuildKit works through the Bocker VM. In the guest, `bocker buildkit serve -H vsock://:PORT` (or `-H unix:///PATH`) serves BuildKit on demand there without registering a builder, and the guest's init keeps it on port 2376. On the host, `bocker buildkit serve --forward ADDRESS` (`unix:///PATH` or `vsock://CID:PORT`; the default with `BOCKER_HOST=vsock://CID:PORT` is `vsock://CID:2376`) listens on BuildKit's usual socket, registers the buildx builder `bocker` there, and relays each build to the guest's BuildKit instead of starting one, so `docker build` on the host builds in the VM and loads the image into the VM's store through the forwarded Engine API. It checks the guest answers before listening (`BuildKit at ADDRESS doesn't answer` otherwise), and `buildkit serve` is no longer sent through the command bridge. The guest's self-test builds a `RUN` step through vsock.

- Docker socket mounts work through the VM forwarder, as in Docker Desktop. `bocker system service --forward` points a bind of `/var/run/docker.sock` (or of the forwarder's own socket) at the guest's Engine API socket, `/run/bocker/docker.sock` (`BOCKER_VM_DOCKER_SOCKET` names another), in `-v` and `--mount` alike and ahead of any `BOCKER_SHARES` rewrite, so Testcontainers, CI runners and other containers that drive Docker reach the engine they run in. `-H` now repeats: the guest's init serves the API on vsock port 2375 and on that socket at once, and the guest's self-test checks a container sees the mounted socket.

- Bind mounts work through the VM forwarder. With `BOCKER_SHARES` set (`HOST=GUEST;...`, as for the command bridge), `bocker system service --forward` rewrites host paths in container create requests (`HostConfig.Binds` and bind `HostConfig.Mounts`, including Windows drive paths) to where the guest sees them, so `docker run -v /Users/me/src:/src` through it mounts your shared folder. A path outside every share gets 400 `Mounts denied: PATH is not in a folder shared with the Bocker VM (...)` and nothing reaches the guest. Without `BOCKER_SHARES`, other paths pass unchanged.

- The Engine API reaches the Bocker VM. In the guest, `bocker system service -H vsock://:PORT` serves it on vsock, and the guest's init keeps it running on port 2375. On the host, `bocker system service --forward ADDRESS` (`unix:///PATH` or `vsock://CID:PORT`) serves the usual socket, and the `bocker` Docker context, and relays each connection byte for byte to that Engine API, so streams and attach work. It asks the guest for `/version` first and prints `forwarded to ADDRESS (Bocker VERSION, API 1.47)`, or refuses a guest that doesn't answer. With `BOCKER_HOST=vsock://CID:PORT`, `bocker system service` stays on the host and forwards to `vsock://CID:2375`.

- BuildKit starts on demand. `bocker buildkit serve [--idle-timeout DURATION]` listens on BuildKit's socket (where the buildx builder `bocker` points), starts rootless `buildkitd` behind it on the first connection and relays each connection to it, so a `docker build` starts BuildKit; with `--idle-timeout` it stops `buildkitd` and exits once no build has been connected for that long. It also takes its socket from systemd socket activation, and SIGTERM stops `buildkitd` with it. `bocker buildkit info` and `start` report it; with `bocker-buildkit.socket` installed, `start` says BuildKit starts on demand (and registers the builder) instead of reporting another process on the socket. A connection that sends nothing, such as those probes, starts nothing. With BuildKit installed, `bocker system service --install` also writes and enables `bocker-buildkit.socket` and `bocker-buildkit.service` (`bocker buildkit serve --idle-timeout 10m`) and registers the buildx builder, so after one `--install` both `docker` and `docker build` start what they need; without BuildKit it says how to add it. `--uninstall` removes those units too.

- `bocker system service --install` writes and enables systemd user units, as Docker's `docker.socket` does: `bocker.socket` listens on the default socket (`%t/bocker/docker.sock`, mode 0600) and the first connection starts `bocker.service`, which runs `bocker system service --idle-timeout 10m` (`--idle-timeout` changes it; `BOCKER_HOME` and the BuildKit paths carry over), so the first `docker` command starts Bocker and it exits when idle. It refuses `-H`; if `systemctl --user` fails, the units stay written and it says what to run. `--uninstall` disables and removes them.

- `bocker system service` can start on demand: it serves on a listening socket that systemd passes by socket activation (`LISTEN_FDS`/`LISTEN_PID`), leaving that socket to systemd, and `--idle-timeout DURATION` (such as `10m`) makes it exit once no connection has been open for that long, so the next connection starts it again. Open connections such as `docker events` or `logs -f` keep it running.

- `bocker system service` on its default socket now creates the Docker context `bocker` pointing at that socket (or points an existing one back there). It doesn't switch to it: run `docker context use bocker` once, and plain `docker` commands reach Bocker, including `docker build` with Bocker's BuildKit after `bocker buildkit start`. A missing or failing `docker` CLI doesn't affect the service, and with `--host` it leaves contexts alone. `bocker buildkit start` now creates the builder `bocker` ahead of that context, because `docker build` in a context uses the builder of the same name and buildx refuses that name once the context exists: it sets the context aside, creates the builder, and puts the context back (selected again if it was).

- `bocker buildkit start` now registers BuildKit with `docker buildx` as the remote builder `bocker` (`default-load=true`, so images load into Bocker through the Engine API), replacing a `bocker` builder that points elsewhere. In the Docker context `bocker`, `docker build` uses it without `DOCKER_BUILDKIT=0`; elsewhere, use `docker build --builder bocker` or `BUILDX_BUILDER=bocker`. It doesn't become any other context's builder, and without `docker buildx` it prints the command to register by hand. Checked end to end with the real `docker buildx inspect bocker`, which reports BuildKit v0.35.2 running.

- `bocker buildkit start` runs `buildkitd` rootless under RootlessKit in the background, with Bocker's youki as its worker, one per store. It serves on `$XDG_RUNTIME_DIR/bocker/buildkitd.sock` (in the store when `XDG_RUNTIME_DIR` is unset) and keeps its root, log and PID record in the store's `buildkit/`. It waits until the socket answers, shows the end of the log if `buildkitd` exits first, clears what a dead one left, and refuses a socket another process serves. `bocker buildkit stop` stops it, and `bocker buildkit info` now says whether it is running, with its PID and socket. The VM image's self-test starts BuildKit this way.

- `bocker buildkit info` shows which `buildkitd` and `rootlesskit` Bocker found and their versions, noting versions it isn't tested with. It looks at `BOCKER_BUILDKITD_PATH` and `BOCKER_ROOTLESSKIT_PATH`, then the `@bocker/buildkit` package installed beside Bocker (it must match Bocker's version), then `PATH`, and says how to install the package when nothing is found. Bocker doesn't start BuildKit yet.

- Optional BuildKit npm packages: `@bocker/buildkit` and its `-linux-x64` and `-linux-arm64` packages carry the unmodified `buildkitd` and `rootlesskit` releases pinned in `scripts/buildkit.pins`, with their licences, so BuildKit installs from npm where `github.com` is blocked. `scripts/fetch-buildkit.sh` checks every download against its pinned digest, and `scripts/stage-buildkit-package.cjs` writes the packages. The main package doesn't depend on them, and Bocker doesn't start BuildKit yet. The VM image now takes the same binaries, so it uses upstream RootlessKit instead of Alpine's package and its build no longer downloads from GitHub.

- The VM image now carries rootless BuildKit: `buildkitd`, `buildctl` and `rootlesskit` from the pinned upstream releases (checked against pinned digests). Its self-test builds a Dockerfile with a `RUN` step using Bocker's youki as BuildKit's worker on cgroup v2, then loads and runs the result with Bocker, on x86-64 and arm64. The image also carries the youki and BuildKit licences in `/usr/share/licenses/`.

- `bocker builder prune` removes build caches that no build is using (`-a`, `-f`, `--filter until=` and `id=`). Through `bocker system service`, `docker system df` now shows the build cache and `docker system prune` clears it.

- `bocker build` now covers the rest of the Dockerfile reference: `COPY` and `ADD` take `--chown`, `--chmod` and `--link` (owners and modes are kept in the built image), `ONBUILD` triggers run in images built from the image, `RUN --mount` gives a step bind, cache, tmpfs, secret and SSH mounts (with the new `--secret` and `--ssh` options) without any of it reaching the image, `RUN --network` picks a step's network, and the `${NAME#…}`, `${NAME%…}` and `${NAME/…}` substitution forms work. Builds sent through `bocker system service` get the same features, except secrets and SSH agents, which need BuildKit.

- `bocker build` now handles more Dockerfiles: `ARG` with `--build-arg`, Docker's variable substitution (`$NAME`, `${NAME:-default}` and friends), `ADD` (local tar archives are unpacked, URLs downloaded), `--target` to stop at a stage, `--label`, and `-t` any number of times or not at all. `docker build` through the Engine API takes the same options and `-q`, and `docker push --all-tags` pushes every tag.

- The Engine API now moves images by archive and registry: `docker save`, `load`, `login`, `push` (with Docker's progress) and `commit` work through `bocker system service`, and so does `docker build` with the classic builder (`DOCKER_BUILDKIT=0 docker build -t NAME .`, showing `Step N/M` lines). Build contexts and image archives stream instead of being held in memory; other request bodies are limited to 16 MiB. Docker Compose v2 runs `up -d`, `ps`, `logs` and `down` through it, on a project's default network too.

- `bocker events` (also `bocker system events`) shows what happened to containers and images, as `docker events` does, with `--since`, `--until`, `--filter` and `--format`. Every change is now written to an event log in the store, so `docker events --since` through the Engine API shows history too, and a change made and undone quickly is no longer missed. Containers also report `kill`, `stop`, `restart`, `rename` and `update`, and images `import`, `load` and `pull`.

- The Engine API's pulls now report progress per layer as Docker does and use the login the Docker client sends, so `docker pull` shows its usual progress and works with `docker login`. `docker import` works through the service, and detach keys (Ctrl+P, Ctrl+Q) now work on any attached input, not only a terminal.

- `bocker system service` now streams over the Engine API: container logs (with `follow` and `tail`), attach (before or after start, with input), `wait` with `next-exit` and `removed`, `AutoRemove`, terminal resize, `exec` (with pipes or a terminal), pulls through `images/create`, and `/events` for containers and images. `docker run` in the foreground, `run -i --rm`, `start -a`, `logs -f`, `exec`, `pull` (and `run` pulling a missing image) and `events` work against it. Events have no history; `meta/DOCKER_DEVIATION.md` lists the differences.

- `bocker system service` now changes the store over the Engine API: containers can be created, started, stopped, restarted, killed, paused, unpaused, waited for, renamed, updated, removed and pruned; images tagged, removed and pruned; networks created, connected, disconnected, removed and pruned; volumes created, removed and pruned. `docker run -d`, `create`, `start`, `stop`, `rm`, `rename`, `update`, `wait`, `tag`, `rmi`, the prune commands and the network and volume commands work against it, with Docker's conflict and not-found answers. Create ignores settings Bocker has no flag for; `meta/DOCKER_DEVIATION.md` lists the differences.

- The Engine API matches Docker more closely: container lists take Docker's filters (`ancestor`, `before`, `since`, `exited`, `health`, `network`, `volume`, `publish`, `expose`, and `name` as a regular expression), images take `until` (in `bocker images` too) and networks `dangling`. Container documents split `Config.Entrypoint` from `Config.Cmd` and show `Config.ExposedPorts`. `docker system df` counts only the files a container changed. `pull` and `push` keep the registry's digest, shown as `RepoDigests` (and by `docker images --digests`).

- `bocker system service` now serves the store read-only over the Engine API: `/images/json`, `/images/{name}/json` and `/history`, `/containers/json` (with `all` and the `id`, `name`, `label` and `status` filters), `/containers/{id}/json`, `/networks` and `/networks/{id}`, `/volumes` and `/volumes/{name}`, and `/system/df`. `docker images`, `ps`, `inspect`, `history`, `network ls` and `inspect`, `volume ls` and `inspect`, and `system df` work against it, with Docker's 404 messages for unknown names and 400 for unsupported filters. Differences, such as no `bridge` network, are in `meta/DOCKER_DEVIATION.md`.

- `bocker system service [-H unix:///PATH]` starts serving the Docker Engine API on a private Unix socket (default `$XDG_RUNTIME_DIR/bocker/docker.sock`), so Docker clients can reach Bocker with `DOCKER_HOST`. This first slice answers `/_ping`, `/version` and `/info`, reporting API version 1.47 and accepting 1.24 and later, so `docker version` and `docker info` work. Other endpoints answer 404 until later slices (`docs/design/engine-api.md`).

- `bocker guest-agent --listen unix:PATH|vsock:PORT` and `BOCKER_HOST=unix:///PATH|vsock://CID:PORT` make up the command bridge that macOS and Windows will use to run Bocker in its Linux VM. The client sends the whole command line, and the agent runs it with the client's input, output, terminal size, signals and exit status. `BOCKER_SHARES` maps shared folders, so the working directory and absolute host paths in bind mounts, file options, build contexts, import archives and `cp` are rewritten for the guest, and unshared paths are refused. The client's environment is forwarded except machine-specific variables.

- `scripts/build-guest.sh x64|arm64` builds the VM image for those VMs: Alpine's kernel and pinned packages with Bocker, youki, `nft` and `uidmap`, written reproducibly as a kernel, an initramfs and a WSL root filesystem with `manifest.json` and `SHA256SUMS`. The guest keeps data on a virtio disk, mounts virtiofs shares, delegates cgroups so resource limits work, and serves the bridge on vsock. `scripts/boot-guest-qemu.sh` boots it, and its self-test runs a rootless container on both architectures under QEMU.

- `@sugatoray-ai/bocker` now installs on any system and adds the native binaries for the machine from a per-platform package: `@bocker/linux-x64` or the new `@bocker/linux-arm64`. On macOS and Windows, `bocker` explains that Linux containers need its managed Linux VM, which is still being built, and exits with status 125. If the platform package is missing (for example after `--omit=optional`), the message names it. The plan for macOS and Windows is in `docs/design/desktop-platforms.md`.

- Containers on a user-defined network that isn't `--internal` can now use UDP to hosts outside Bocker's networks. The network helper relays it from the host through a transparent proxy in its own namespace (it needs `nft` with `tproxy`). Replies come from the address the container sent to. Idle flows close after 30 s, or 120 s once answered. `ping` still doesn't work from user-defined networks, by decision: relaying it needs host settings many systems don't have.

- `create`, `run` and Compose accept `--dns`, `--dns-search`, `--dns-option` (or `--dns-opt`) and `--add-host` (`dns`, `dns_search`, `dns_opt` and `extra_hosts` in Compose). On a user-defined network the resolver at `127.0.0.11` forwards that container's outside names to its `--dns` servers; on `none` or `host` the servers go into a generated `/etc/resolv.conf`. `--add-host NAME:host-gateway` maps to the host's address, or to `BOCKER_HOST_GATEWAY_IP`. `inspect` shows the values.

- Containers on a user-defined network that isn't `--internal` can now open TCP connections to hosts outside Bocker's networks. The network helper relays them from the host, using an `nftables` redirect in its own namespace, so `nft` must be installed. DNS still goes through `127.0.0.11`; other UDP and ICMP (`ping`) don't leave. An `--internal` network gives no default route, and a container with only internal networks gets no answers for outside names.

- Containers on the same user-defined network now reach each other and resolve each other's names, network aliases (including Compose service names) and short IDs through `127.0.0.11`; other names are forwarded to the host's resolvers. Containers on different networks stay isolated. `network connect` and `disconnect` take effect on running containers. Networked containers share one rootless user namespace owned by a helper that Bocker starts on demand; non-root container users on a network need `newuidmap` and `newgidmap`. This has not yet been run with the bundled runtime.

- Containers on user-defined networks get generated `/etc/resolv.conf` and `/etc/hosts` files at each start. `create`, `run`, `network connect` and Compose refuse `--privileged` and `--cap-add SYS_ADMIN`, `NET_ADMIN` or `ALL` on a user-defined network. The internal network holder can now add and remove a running member's networks and detaches a member when its workload exits; `network connect` and `disconnect` use it for containers it has attached.

- Added an internal network holder, the helper process that will connect containers on the same user-defined network. It creates a bridge per network and an endpoint per container without root, stops after 60 seconds with nothing attached, and rebuilds a running member's links after a crash. Containers don't use it yet.

- `inspect` and `container inspect` accept several containers. `ps` accepts `-q` and `--no-trunc`.

- Added `network create`, `ls`, `inspect`, `rm`, `prune`, `connect` and `disconnect` for user-defined networks, with subnets and gateways, labels, `--internal`, filters and `--format`. `create` and `run` join a network with `--network NAME` (or `--net`), and accept `--network-alias` and `--ip`. Each member gets an address on the network's subnet, shown in `inspect` and `network inspect`. Compose creates a `<project>_default` network and declared `networks`, joins services with their service name as an alias, and removes the networks on `down`. Containers on a network are still isolated from each other until shared network namespaces are added.

- `BOCKER_PUBLISH_ADDRESS` sets the default listen address for `-p` without an IP, `-P` and Compose `ports`, for example `0.0.0.0` to match Docker. Loopback remains the default.

- `create` and `run` publish UDP ports with `-p HOST:CONTAINER/udp`, port ranges such as `-p 8000-8002:80-82` or `-p 9000-9010:80`, and every exposed port with `-P`/`--publish-all`, including ports added with `--expose`. `port` shows each mapping's protocol and accepts `PORT/udp`. Dockerfile builds expand `EXPOSE` ranges, and Compose `ports` accept ranges and `/udp`.

- Added `volume create`, `ls`, `inspect`, `rm` and `prune` for local volumes, with labels, filters and `--format`. `create` and `run` mount named volumes and anonymous volumes with `-v`, file and directory binds, and `--mount type=bind|volume|tmpfs` and `--tmpfs`. An empty volume is filled from the image path it covers unless `nocopy` is given. Image `VOLUME` paths get anonymous volumes, and Dockerfile builds accept `VOLUME`. `rm -v` and `run --rm` remove a container's anonymous volumes. Compose named volumes are stored as `<project>_<volume>` volumes, and earlier Compose volume data moves into them on the next `up`.

- `create`, `run` and `exec` accept `--user USER[:GROUP]`, and `create` and `run` accept `--group-add`. Names resolve through the image's passwd and group files, image `USER` settings are honored, and non-root users map through subordinate ID ranges. Compose services accept `user` and `group_add`.

- `create` and `run` accept resource limits (`--memory`, `--memory-reservation`, `--memory-swap`, `--cpus`, `--cpu-shares`, `--cpu-period`, `--cpu-quota`, `--cpuset-cpus`, `--cpuset-mems`, `--pids-limit`, `--ulimit`, `--shm-size`) and security options (`--read-only`, `--cap-add`, `--cap-drop`, `--privileged`, `--security-opt no-new-privileges` and `seccomp=unconfined`). `update` and `container update` change limits and restart policies of existing and running containers. Compose services accept the matching keys.

- `create` and `run` accept `--restart` policies (`no`, `on-failure[:MAX]`, `always`, `unless-stopped`) and health check options (`--health-cmd`, `--health-interval`, `--health-timeout`, `--health-retries`, `--health-start-period`, `--no-healthcheck`). Detached containers restart with an exponential backoff and run health checks inside the container. `ps` shows the health status, and `inspect` reports `restart_count` and the recent check results. Dockerfile builds accept `HEALTHCHECK`, and Compose services accept `restart` and `healthcheck`.

- Added `search` for Docker Hub and other registries, with `--limit`, `--filter`, `--no-trunc` and `--format`. Registries without the v1 search API, including Bocker Registry, are searched through their repository catalog.

- Added `--platform` to `pull` and `image pull` to select a platform from a multi-platform image.

- Added `manifest create`, `inspect`, `annotate`, `push` and `rm` for publishing multi-platform manifest lists built from images in the same repository.

- Added `--platform` to `create` and `run`. A local image for another platform is replaced by a pull of the requested one, and `--pull=never` reports the mismatch.

- Registry pulls and pushes without a saved Bocker login now use Docker's per-registry credential helpers, default credential store or plaintext `auths` from `$DOCKER_CONFIG` or `~/.docker/config.json`.

- Added detach keys to foreground `run -it` and `start -ai`, with `--detach-keys` on both. They exit with status 0 and leave the workload running; `run --rm` removes the container when it exits later. `run` accepts `--sig-proxy`.

- Attach clients and the npm launcher fallback now forward Docker's signal set: every catchable standard signal except CHLD, PIPE, URG, WINCH and fault signals.

- Added separate stdout and stderr streams to `logs`, `attach` and `container attach` for detached executions. Containers started by older releases replay their stored output as stdout.

- Added terminal resizing: `attach` and foreground `run -it` and `start -ai` apply the client window size to the workload terminal on connect and after each resize.

- Added terminal input and default or custom detach keys to `attach` and `container attach`, including Docker’s client exit status on detach.

- Added detached TTY launch, start, restart and attachment. Interactive containers retain their stdin setting on subsequent detached starts.

- Added `attach` and `container attach` for detached non-TTY executions, including interactive input for `run -di` and common signal forwarding through the npm launcher.

- Added `container ls`, `container kill` and `container wait`. Batch wait now reports successful exit codes even when other names fail.

- Added streaming and one-shot container resource statistics with table, JSON and template output.

- Added Dockerfile `STOPSIGNAL`, image stop defaults, `--stop-signal`, `--stop-timeout`, and `container restart`.

- Added batch `start`, `stop`, and `rm` with `container` aliases, stop signal and timeout overrides, and forced removal.

- Added `top` and `container top` to list Linux workload processes with configurable columns.

- Updated `container prune` to report full IDs and writable file sizes, counting hard links once.

- Added `rename` and `container rename` for running and stopped containers, with immediate reuse of the previous name.

- Added stable container IDs, short ID lookup and the container ID column in `ps`.

- Added `container prune` with confirmation, age and label filters, and an estimate of reclaimed storage.
- Added `--label`, `-l`, and `--label-file` for container creation and execution. Inspection and commits retain the merged labels.
- Added repeated `--env-file` options and host variable lookup with `-e NAME` for `create` and `run`.
- Added batch `pause` and `unpause`, their `container` aliases, and paused status in `ps`.
- Added `commit` and `container commit` to create a local image with a new OCI layer, effective container settings, and optional Dockerfile changes.
- Added `diff` and `container diff` to report added, changed, and deleted paths relative to the original image.
- Bundled the Rust `bocker` CLI and OCI runtime in the Linux x86-64 npm package for Node.js 22 and newer. The package supports rootless containers, Dockerfile builds and Compose projects within the supported syntax, and TCP port publishing.
- Added `--pull=missing|always|never` for `run` and `create`, local image tagging, and the `image pull` and `rmi` aliases.
- Added Docker archive export with `save` and `image save`. `load` also reads native OCI image-layout archives with platform selection and digest verification, and `save --format oci` exports them.
- Added `import` for root filesystem archives from a file, stdin, or HTTP(S), with optional tagging, a history message, Dockerfile configuration changes, and Linux platform metadata.
- Added `image history` with platform selection and table, JSON, quiet, and Go-template output. Dockerfile builds record their steps in image history.
- Added registry `login --password-stdin` and `logout`, authenticated pulls, and `push` for tagged single-platform OCI images.
- Added `registry serve` and `registry user add --password-stdin` for a persistent local OCI registry. The bundled dashboard supports repository search, image inspection, and copying pull commands. The default loopback port is `5000`, configurable through `BOCKER_REGISTRY_PORT` or `--port`.
- Added authenticated tag deletion through the dashboard and OCI Distribution API. Dashboard deletion requires confirmation and checks the manifest digest before removing the tag.
- Added `registry gc --dry-run` to report reclaimable blobs and bytes, and `registry gc` to remove them. Both require a stopped registry. Cleanup preserves content reachable from remaining tags and keeps unfinished uploads resumable.
- Added HTTPS for the registry and dashboard with `registry serve --listen --tls-cert --tls-key`. Listening outside loopback requires TLS.
- Added live per-repository `read`, `write`, and `admin` grants through `registry user grant` and `registry user revoke`. HTTPS requires explicit grants, and the dashboard and OCI API enforce the same access.
- Added `images` and `image ls` filters for references, labels, dangling status, and image creation order. These commands support table, JSON, and Go-template output.
- Added batch removal to `rmi` and `image rm`. A missing reference produces an error while other valid removals proceed.
- Added `image prune` and `image prune --all` for the local image store, with confirmation, age and label filters, and a reclaimed storage report.
- Added `restart` for created, running, and stopped non-TTY containers, including batch restarts and configurable stop behavior.
- Added `logs --follow` to stream detached container output until it stops.
- Added `kill` with default SIGKILL, custom named or numeric signals, and batch targets.
- Added `wait` for attached or detached container exit codes, including workloads that have already exited.
- Added `cp` and `container cp` for files, folders, and tar streams between the host and a container's stored root filesystem.
- Added `export` and `container export` to archive a container's current filesystem to stdout or a file.

### Fixed

- Refresh Alpine 3.22 VM image pins on Linux x64 and arm64 (BusyBox, apk-tools/libapk2, linux-virt and mdev-conf) and the checksummed apk bootstrap to restore clean package resolution after mirror rollover. Both 45-package locksets resolve against signed indexes; guest assembly and boot still need verification.
- `scripts/licenses.py` retries a download that fails with a 429 or 5xx answer or a dropped connection (six retries, after 1, 2, 4, 8, 16 and 32 seconds, about a minute in all; `BOCKER_LICENSES_RETRY_DELAYS` overrides them), so an outage of `raw.githubusercontent.com` no longer fails the build. Three retries over 7 seconds were not enough: the Linux CI job of #24 failed on 503 answers for Rust's `LICENSE-MIT`. A 404 is not retried.
- A short-lived detached workload could report a startup failure when it finished during the first status check. The client now recognizes a completed launch and `wait` reports the workload exit code.

### Changed

- Renamed the four pre-release `@bocker/guest-<platform>` packages to `@bocker/vm-<platform>`. Update local scripts from `BOCKER_GUEST_IMAGE_*` to `BOCKER_VM_IMAGE_*`, including `BOCKER_VM_IMAGE_SOURCE_TYPE=npm` for installations behind a firewall.

- The version is now 0.30.0 (it was 0.3.0): the Cargo package, `@sugatoray-ai/bocker`, all thirteen `@bocker/*` packages and their `optionalDependencies`, and the VM image release tag `bocker-v0.30.0`. `scripts/bump-version.cjs NEW_VERSION` makes this change in one step.
- VM settings use separate prefixes for the image and the running machine. Scripts must use the new names. Those about the VM image start with `BOCKER_VM_IMAGE_`: `BOCKER_VM_IMAGE_SHA256` (was `BOCKER_GUEST_SHA256`), the build-time pins `BOCKER_VM_IMAGE_SHA256_X64` and `BOCKER_VM_IMAGE_SHA256_ARM64` (also the lines of the release's `pins.env`), `BOCKER_VM_IMAGE_PACKAGE_PATH`, and for the build scripts and tests `BOCKER_VM_IMAGE_CACHE_PATH`, `BOCKER_VM_IMAGE_OUT_PATH` and `BOCKER_VM_IMAGE_BUILD`. Those about the running VM start with `BOCKER_VM_`: `BOCKER_VM_DOCKER_SOCKET`, `BOCKER_VM_BUILDKIT_SOCKET` and `BOCKER_VM_ROOT` (were `BOCKER_GUEST_DOCKER_SOCKET`, `BOCKER_GUEST_BUILDKIT_SOCKET` and `BOCKER_GUEST_ROOT`).
- Environment variables that name a path now end in `_PATH`, with no fallback to the old names: `BOCKER_VFKIT_PATH`, `BOCKER_WSL_PATH`, `BOCKER_BUILDKITD_PATH`, `BOCKER_ROOTLESSKIT_PATH`, `BOCKER_VM_IMAGE_PACKAGE_PATH`, `BOCKER_BUILDKIT_PACKAGE_PATH`, `BOCKER_SUBUID_PATH` and `BOCKER_SUBGID_PATH` (were `BOCKER_SUBUID_FILE` and `BOCKER_SUBGID_FILE`) for the CLI, and for the build scripts `BOCKER_PACKAGE_ROOT_PATH`, `BOCKER_YOUKI_ARCHIVE_PATH`, `BOCKER_LIBSECCOMP_SYSROOT_PATH`, `BOCKER_VFKIT_BINARY_PATH`, `BOCKER_VFKIT_LICENSE_PATH`, `BOCKER_VFKIT_CACHE_PATH`, `BOCKER_VFKIT_PINS_PATH`, `BOCKER_BUILDKIT_ARCHIVE_PATH`, `BOCKER_BUILDKIT_LICENSE_PATH`, `BOCKER_BUILDKIT_SOURCE_PATH`, `BOCKER_ROOTLESSKIT_ARCHIVE_PATH`, `BOCKER_ROOTLESSKIT_LICENSE_PATH`, `BOCKER_BUILDKIT_CACHE_PATH`, `BOCKER_BUILDKIT_PINS_PATH`, `BOCKER_VM_IMAGE_CACHE_PATH`, `BOCKER_VM_IMAGE_OUT_PATH`, `BOCKER_LICENSES_PY_PATH`, `BOCKER_LICENSES_CACHE_PATH` and `BOCKER_SOURCES_CACHE_PATH`. `BOCKER_HOME` keeps its name.

- The thirteen companion packages for `@sugatoray-ai/bocker` (six platform packages, three BuildKit packages and four VM images) are now checked in under `src/platform-packages/<package>/`, each with a hand-written `package.json` and `README.md`, instead of being generated into the ignored `npm/` directory. Staging copies only binaries, licences and `THIRD_PARTY.md` into them and refuses a manifest with the wrong name, platform, files or shared fields. `scripts/sync-platform-packages.cjs` copies the version, author, licence and links from the main package, the BuildKit versions from `scripts/buildkit.pins`, and the version into `optionalDependencies`; `--check` reports drift.
- The release build script is now `scripts/build-linux.sh x64|arm64` (it was `scripts/build-linux-x64.sh`). It cross-builds arm64 with `cargo-zigbuild` when no musl cross compiler is installed, and takes a local youki archive through `BOCKER_YOUKI_ARCHIVE_PATH`. `scripts/stage-platform-package.cjs` writes each platform package, with the binaries' licence notices. The main package no longer contains native binaries.

- `inspect` always prints a JSON array, as Docker does, so read `.[0].container` where scripts read `.container`. `ps` prints Docker's columns and status text (`Up 5 minutes`, `Exited (0) 2 minutes ago`, `Created`, `(Paused)`), and lists published ports the way Docker groups them.
- `-v` creates a missing host directory, and binds and volumes are mounted recursively, both as in Docker. `--mount` accepts `bind-recursive=enabled|disabled`.
- Images with a non-root `USER` no longer fail at creation; they run as that user when subordinate ID ranges are configured.

- The package manifest now declares Rust 1.98.1 as its minimum supported version, matching its locked dependencies. Older compilers fail with a clear version error.
- Local image commands, builds, and container creation now resolve Docker Hub aliases and unique short image IDs.
