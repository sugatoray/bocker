![Bocker: run Linux containers without installing Docker or Podman](https://raw.githubusercontent.com/sugatoray/bocker/master/src/packages/bocker/docs/banner/banner_2x.png)

# Bocker

Run Linux containers without installing Docker or Podman. Bocker runs rootless on Linux and manages a Linux VM on macOS and Windows. You can pull images from a registry, build them locally or load them from an archive.

## Install

Use Node.js 22 or newer. npm selects a prebuilt package for your operating system and CPU. Keep optional dependencies enabled so npm installs the native binary.

```sh
npm install --global @sugatoray-ai/bocker
bocker --version
```

| Host | Requirements |
|---|---|
| Linux x64 or ARM64 | cgroup v2, unprivileged user namespaces and permission to mount rootless filesystems. Run as a regular user. |
| macOS on Apple silicon or Intel | Hardware virtualization support. The client includes vfkit. |
| Windows x64 or ARM64 | WSL2. If needed, run `wsl --install` as an administrator and restart Windows. |

### Run your first container

On macOS and Windows, the first container command starts the Bocker VM automatically. If GitHub Releases is blocked, [install the VM image through npm](#behind-a-firewall) first.

```sh
bocker run --rm alpine echo hello
```

### Install from local archives

For a local install, pass the launcher and matching native tarball together. This example uses Linux x64 and a Docker image archive.

```sh
npm install --global ./bocker-linux-x64-0.40.0.tgz ./sugatoray-ai-bocker-0.40.0.tgz
bocker load -i image.tar
bocker images
bocker run --rm my-image:tag
```

`load` reads a Docker or OCI image-layout tar archive from a file or stdin. Plain tar, gzip, and Zstandard archives are supported. The image must match the host Linux architecture to run.

### macOS and Windows

Bocker starts a managed Linux VM when a command needs it. [How the Bocker VM works](https://github.com/sugatoray/bocker/blob/master/docs/design/desktop-platforms.md)

- Ordinary commands start the VM first when needed ("Starting the Bocker VM..." on standard error), with your home folder (macOS) or your drives (Windows) shared at the same paths, so `-v`, `-f`, `--env-file` and build contexts in them work.
- `bocker machine status`, `stop`, `rm` and `start` (with `--cpus`, `--memory` and `--disk-size` on macOS) manage the VM; `bocker machine fetch` fetches the VM image and checks every file against a SHA-256 the build pins.
- On macOS, published TCP and UDP ports (`-p 8080:80`, `-p 5353:53/udp`) open on the Mac too, as with Docker Desktop; WSL does this itself on Windows. `bocker system service` and `bocker buildkit serve` forward Docker tools to the VM: on macOS through Unix sockets (`docker context use bocker`), on Windows through the named pipes `npipe:////./pipe/bocker_engine` (`$env:DOCKER_HOST = "npipe:////./pipe/bocker_engine"`) and `npipe:////./pipe/bocker_buildkit` (`docker buildx create --name bocker --driver remote npipe:////./pipe/bocker_buildkit`). On Windows each connection runs a relay in the WSL distribution through `wsl.exe`, which starts the guest's service on first use and maps `C:\...` paths in `-v` and `--mount` to `/mnt/c/...`.

#### Behind a firewall

Bocker prefers the installed VM image package. If absent, it downloads the image from GitHub Releases on first use. Set `BOCKER_VM_IMAGE_URL` to use an internal release mirror. To get the image entirely through npm, install the optional VM image matching your client and launcher version.

| Host | Client installed by npm | Optional VM image |
|---|---|---|
| macOS on Apple silicon | `@bocker/darwin-arm64` | `@bocker/vm-darwin-arm64` |
| macOS on Intel | `@bocker/darwin-x64` | `@bocker/vm-darwin-x64` |
| Windows on Arm64 | `@bocker/win32-arm64` | `@bocker/vm-win32-arm64` |
| Windows on x64 | `@bocker/win32-x64` | `@bocker/vm-win32-x64` |

On Apple silicon, install the launcher and optional image together.

```sh
npm install --global @sugatoray-ai/bocker @bocker/vm-darwin-arm64
bocker ps
```

If you have local tarballs, replace the npm install command above with this one.

```sh
npm install --global ./sugatoray-ai-bocker-0.40.0.tgz ./bocker-darwin-arm64-0.40.0.tgz ./bocker-vm-darwin-arm64-0.40.0.tgz
```

On Windows x64, use PowerShell.

```powershell
npm install --global @sugatoray-ai/bocker @bocker/vm-win32-x64
bocker ps
```

With `BOCKER_VM_IMAGE_SOURCE_TYPE` unset, Bocker selects the installed package automatically. A version or platform mismatch produces a local error. Set `BOCKER_VM_IMAGE_SOURCE_TYPE=npm` to require the package even when absent. Bocker then shows the install command. Set the variable to `default` or `download` to select GitHub Releases or your configured mirror even with the package installed.

Bocker reuses verified VM files across sources. Run `bocker machine fetch --force` to refresh all boot files from the selected source. The VM data disk is separate.

On macOS, Bocker checks the guest agent and reuses a single port forwarder. If the agent stops responding, check for active workloads before running `bocker machine stop` followed by `bocker machine start`. Stopping the VM interrupts running containers.

Either way, Bocker verifies the manifest against the SHA-256 pinned in the client and checks each file against the manifest. npm never installs a VM image package by itself, so the default install stays small.

### How the client reaches Linux

On macOS and Windows, Bocker finds its VM by itself, so you don't need to set `BOCKER_HOST`. Leave it out of `~/.zshrc` and other startup files: while it is set, commands go to that address, and Bocker doesn't start the VM for them. It is for one command that should reach another Linux guest.

The VM image includes a bridge that runs commands inside Linux. `bocker guest-agent --listen unix:/path/agent.sock` (or `vsock:PORT`) serves commands, and `BOCKER_HOST=unix:///path/agent.sock bocker ps` sends one. The client passes its input, output, terminal, signals and exit status, and forwards its environment except machine-specific variables such as `PATH` and `HOME`. `BOCKER_SHARES="/Users/me=/Users/me"` lists the folders the guest can see (`HOST=GUEST`, separated by `;`). The client then translates its working directory and absolute paths in `-v`, `-f`, `--env-file`, `-o`, `-i`, build contexts and `cp`, and refuses a path outside every share. Docker tools reach the VM too: the guest serves the Engine API on vsock port 2375 (`bocker system service -H vsock://:2375`), and `bocker system service --forward vsock://CID:2375` on the host (the default when `BOCKER_HOST=vsock://CID:PORT` is set) serves the usual Docker socket and relays it there. With `BOCKER_SHARES` set, it rewrites `-v` and `--mount` paths in those requests to the guest's and refuses folders that aren't shared, as `bocker` itself does through the bridge; `docker inspect` and `docker ps` show your paths, not the guest's. A container that mounts the Docker socket (`-v /var/run/docker.sock:/var/run/docker.sock`, as Testcontainers and CI runners do) gets the guest's own Engine API socket, as with Docker Desktop.

Export local images with `bocker save -o image.tar my-image:tag`. Omit `-o` to stream the archive to stdout. Images already in a store created by an earlier Bocker version can be exported from their saved metadata. Their config may be reserialized, which can change the image ID on reimport.

## Exchange OCI archives

```sh
bocker load -i alpine-oci.tar
bocker load --platform linux/arm64 -i multi-platform-oci.tar
bocker images --tree
bocker save --format oci -o alpine-oci.tar alpine:3.22
```

`load` recognizes native OCI image layouts and keeps all platforms in them under one name. Use `--platform` to load only some, separated by commas. `bocker images --tree` shows which platforms an image has. Bocker checks each manifest, config, and layer blob sizes and SHA-256 digests, then verifies the uncompressed layer digests before recording any image tags. An OCI reference annotation that is a valid image name becomes a local tag. For example, `alpine-smoke` becomes `alpine-smoke:latest`.

`save --format oci` writes `oci-layout`, `index.json`, and content-addressed blobs while preserving the original image config bytes and ID. An image with several platforms is exported as a whole, or with `--platform` only in part. The archive can include several image references. Images from older stores may need to be reloaded if the original config bytes or layer metadata are missing. Standard Docker archives remain the default for `save`. Archives containing both Docker and OCI manifests use the Docker archive path on load, except for images with several platforms.

## Refer to a local image

```sh
bocker image ls --filter 'reference=team/*:dev' --format 'table {{.Repository}}\t{{.Tag}}\t{{.ID}}'
bocker images --filter dangling=true --quiet --no-trunc
```

Use `--filter` with `reference`, `label`, `dangling`, `before`, or `since`. `--format json` emits one JSON object per row. The plain listing has the columns of Docker 29, where `U` under EXTRA marks an image that a container uses. Use `--format table` for separate repository, tag, creation age, and size columns. Untagged images show only with `-a` or `--filter dangling=true`.

Pass several tags or IDs to `bocker image rm` or `bocker rmi` to remove them in one call. If any reference fails, the command exits with an error and still applies valid removals. Remaining images retain any layers they share with the removed images. An image that a container uses is kept: add `--force` to remove it when the container is stopped, or stop the container first when it is running. An image ID with several tags also needs `--force`. `bocker rmi --platform linux/arm64 --force IMAGE` removes one platform of an image and keeps the others, for every name of that image.

`bocker images --digests` shows the digests that registries gave your images at pull and push.

`bocker image prune` removes unused untagged images. Add `--all` to include unused tagged images or `--force` to skip confirmation. Narrow the selection with `--filter until=168h`, `--filter 'label=team=backend'`, or `--filter 'label!=keep'`. The `until` filter also accepts Unix seconds and calendar timestamps. Dates without a timezone use UTC. Prune preserves images referenced by created, running, and stopped containers.

An omitted tag defaults to `latest`. Docker Hub names such as `alpine:3.22`, `docker.io/library/alpine:3.22`, and `index.docker.io/alpine:3.22` resolve to the same image. Existing tags can be used without migrating the store.

Image commands also accept a full SHA-256 image ID or a unique lowercase hex prefix, with or without `sha256:`. If a bare prefix also names a local tag, Bocker selects the tag. Use the `sha256:` form or a longer prefix to identify the image explicitly. An ambiguous prefix returns an error.

## Import a root filesystem and inspect history

```sh
bocker import --message "Local snapshot" rootfs.tar my-image:local
bocker run --rm --pull=never my-image:local /bin/sh -c 'echo ready'
cat rootfs.tar.gz | bocker image import - my-image:stream
bocker import -c 'ENV MODE=dev' -c 'CMD ["/app/start"]' rootfs.tar my-image:dev
bocker import --platform linux/arm64/v8 https://example.org/rootfs.tar.gz my-image:arm
bocker image history my-image:local
bocker history --no-trunc --human=false --format json my-image:local
bocker image history --platform linux/arm64 --format '{{.ID}} {{.CreatedBy}}' my-image:arm
```

`import` accepts a root filesystem tar from a file, stdin (`-`), or an HTTP(S) URL. It supports gzip and Zstandard compression. A successful import prints the full image ID. If you omit the tag, use that ID. Import creates one filesystem layer and defaults to the host Linux platform. `--platform OS/ARCH[/VARIANT]` can label a filesystem for export or inspection on another architecture. Running an imported image requires a compatible host. Use `load` for image archives made with `docker save`.

Repeat `--change` (`-c`) to set image config with `CMD`, `ENTRYPOINT`, `ENV`, `EXPOSE`, `HEALTHCHECK`, `LABEL`, `ONBUILD`, `STOPSIGNAL`, `USER`, `VOLUME`, or `WORKDIR`. Use an explicit command when the image has no default. Imported metadata is retained on save. Image `VOLUME` paths become anonymous volumes when a container is created, and exposed ports are published only when requested. Health checks and inherited `ONBUILD` triggers are tracked separately.

`history` shows recorded entries newest first in a table, as newline-delimited JSON, or through `--format '{{.Field}}'` or `--format 'table {{.Field}}'`. Fields include `ID`, `CreatedAt`, `CreatedBy`, `CreatedSince`, `Size`, and `Comment`. Templates support Docker helpers such as `json`, `upper`, `lower`, `title`, `split`, `join`, `pad`, and `truncate`. Use `--quiet` for IDs, `--no-trunc` for full IDs and commands, and `--human=false` for timestamps and sizes in bytes. `--platform` checks the selected image against its stored platform. Missing fields and sizes without a known layer match appear blank.

Bocker-built images record Dockerfile steps. The builder stores one flattened filesystem layer, so its total size appears on the snapshot row. Step rows preserve the instructions and show zero bytes.

## Work with containers

Container commands accept names, full 64-character IDs and unique prefixes. `inspect` returns the full ID in `Id` of each entry. `ps` shows its first 12 characters. Ambiguous prefixes are rejected. Use `bocker ps -a` to find stopped containers. `ps` prints Docker's columns, including the command, creation time, status such as `Up 5 minutes` or `Exited (0) 2 minutes ago`, and published ports; add `-q` for IDs only, `--no-trunc` for full IDs and commands, or `-s` for sizes. The newest container comes first, and `-n 3` or `-l` shows the last created ones. `bocker inspect web db` prints a JSON array in Docker's layout, and fails with `no such object` for a name it cannot find. It also finds images, networks and volumes; `--type` limits it to one kind and `--size` adds a container's file sizes. Add `--format '{{.Name}} {{.State.Status}}'` to print only what you need. Old stores get reproducible IDs based on their original container records.

Narrow the list with `--filter`, and choose its columns with `--format`:

```sh
bocker ps -a --filter status=exited --filter label=tier=web
bocker ps --format 'table {{.Names}}\t{{.Status}}\t{{.Ports}}'
```

Repeat a filter key to accept any of its values; different keys must all match. `--format json` prints one JSON object per container.

Run `bocker rename app api` to change the name from `app` to `api`. The ID and existing hostname stay the same. A container started with `--rm` is cleaned up by ID even if its old name has been reused.

Use `bocker start app db`, `bocker stop --timeout 5 app db` or `bocker rm app db`. Stop accepts `--signal`, `--timeout -1` to wait indefinitely and the older `--time` spelling. An error for one target does not prevent the others from running. `rm -f` sends SIGKILL before removing a running workload. Only one container can be started with `--attach`.

Use `bocker top app` or `bocker container top app -eo pid,ppid,comm`. Bocker reads Linux process information directly. It takes the usual options of `ps`, such as `aux`, `-elf`, `axf`, `-o pid,user,%cpu,args` and `--sort=-rss`. User names are those of your computer, where the container's `root` is you. When PID namespace information is unavailable, Bocker follows the init process tree and can miss separate exec sessions.

Use `bocker run --env-file defaults.env --env-file local.env -e MODE=test alpine:3.22 env` to layer settings. `create` and `run` apply `--env-file` files in order, then apply explicit `-e` overrides. Bare keys read the host environment. When the host key is absent, a bare key in a file is skipped and `-e NAME` removes that variable. Files contain one `KEY=value` or bare name per line. Blank lines and lines starting with `#` are skipped. Quotes and inline comments are literal parts of the value. Environment values are visible in container inspection and committed images.

Use `bocker create --name app --label-file defaults.labels -l stage=test alpine:3.22` to override image labels. Enter one `key=value` per line in a label file. Bare names in a file are skipped. A bare name on the command line sets an empty value. Check them with `bocker inspect -f '{{json .Config.Labels}}' app`.

Use `bocker restart --time 5 app` to restart an existing container in place. It keeps the container's writable filesystem. `--signal` overrides the default `TERM`, and `--time -1` waits indefinitely for the container to stop. Pass several names to restart them in one call.

Use `bocker run -d --restart on-failure:3 --name worker my-image` to restart a failing workload up to three times. `--restart always` and `unless-stopped` restart after any exit, and `no` is the default. Bocker waits 100 ms before the first restart and doubles the delay after each quick exit, up to one minute. `bocker stop worker` and `bocker kill worker` leave the container stopped, and the next `start` resets `RestartCount` in `bocker inspect worker`. Restarts are run by the container's detached monitor, so they apply to `run -d`, `start` and `run -it`, but not to foreground runs without a TTY or after the host reboots. Bocker has no daemon, so `unless-stopped` behaves like `always`.

Use `bocker run -d --health-cmd 'wget -q -O- http://localhost/' --health-interval 10s --health-retries 3 --name web my-image` to check a service. Health options override the image's `HEALTHCHECK` one at a time, and `--no-healthcheck` disables it. The status starts as `starting`, becomes `healthy` after a check passes and `unhealthy` after the given number of consecutive failures. Failures during `--health-start-period` do not count. `bocker ps` shows it after the status, as in `Up 5 minutes (healthy)`. `bocker inspect web` shows `Status`, `FailingStreak` and the last five results in `Log`, under `State.Health`. A check that runs longer than `--health-timeout` (30 seconds by default) is stopped and recorded with exit code -1.

Use `bocker run -d -m 256m --cpus 1.5 --pids-limit 100 --ulimit nofile=1024:2048 --name api my-image` to limit a container. `--memory-reservation`, `--memory-swap` (`-1` for unlimited swap), `-c`/`--cpu-shares`, `--cpu-period`, `--cpu-quota`, `--cpuset-cpus`, `--cpuset-mems` and `--shm-size` are also available. Sizes use binary units such as `64m` and `1g`, and the memory limit must be at least 6 MB. A rootless user needs delegated cgroup v2 controllers for cgroup limits; without them the container fails to start, and `bocker logs` shows the runtime error. Change limits or the restart policy later with `bocker update --memory 512m --restart always api`, which also applies new limits to a running container.

Use `--ipc`, `--pid`, `--uts` and `--cgroupns` with `host` to share shared memory, processes, the host name or the names of cgroups with the host. `--ipc container:NAME` and `--pid container:NAME` share them with another container that runs, which needs `--ipc shareable` for the first. `--sysctl net.core.somaxconn=1024` sets a kernel setting of the container, `--umask 027` the permissions of new files, and `--oom-score-adj 500` makes the kernel end the container sooner when memory is short. `--cgroup-parent` takes a cgroup that you can write to. Container root stays you in all of them, so Bocker refuses what needs root on the host, and says why.

Bocker starts containers with seven capabilities (`CHOWN`, `DAC_OVERRIDE`, `FOWNER`, `KILL`, `NET_BIND_SERVICE`, `SETGID` and `SETUID`), no-new-privileges and a seccomp filter, which is stricter than Docker's defaults. They let images such as nginx, Apache and Redis start as root, take over their folders and switch to another user. Servers can listen on ports below 1024, such as 80, as any user, except with `--network host`. Remove capabilities with `--cap-drop`, or all of them with `--cap-drop ALL`. Use `--cap-add SYS_CHROOT` (or `ALL`) to grant more capabilities, `--read-only` for a read-only root filesystem, and `--security-opt no-new-privileges=false` or `--security-opt seccomp=unconfined` to relax the defaults. `--privileged` grants every capability and removes the seccomp filter and the `/proc` masks. All of these stay inside the rootless user namespace, so they never give the container more access than the invoking user.

Use `bocker run -u app --group-add audio my-image id` to run as an image user. `--user` takes `USER[:GROUP]` by name or numeric ID and overrides the image `USER`. When both are omitted, Bocker defaults to `0:0` and adds only groups requested through `--group-add`. Names come from the image's `/etc/passwd` and `/etc/group`. A user named without a group also gets its supplementary groups, and `HOME` follows the passwd entry unless set with `-e`. Container root is always you. Any other user or group, also one that a container started as root switches to, maps through your subordinate ranges in `/etc/subuid` and `/etc/subgid`, which need the `newuidmap` and `newgidmap` tools from the `uidmap` package. Add a range with `sudo usermod --add-subuids 100000-165535 --add-subgids 100000-165535 $USER`. Image files stay owned by you on the host, so inside the container they appear owned by root. A non-root user can read them and write to world-writable paths, such as `/tmp`, and to bind mounts it has permission for. `bocker exec -u` accepts users within the container's existing mapping.

Use `bocker run --init my-image` when the main process does not handle signals or clean up its child processes. Bocker mounts its own binary read-only at `/sbin/docker-init` and runs your command under it, with the same exit status. `BOCKER_INIT_BINARY_PATH` names another init. A Bocker that you built yourself may need a system library that the image lacks; Bocker then prints a warning, and released packages do not have this limit.

`create` and `run` inherit the image stop signal. `--stop-signal` and `--stop-timeout` set per-container defaults. `stop` and `restart` accept one-time overrides. Commit preserves the effective signal. For example, `bocker create --stop-signal SIGINT --stop-timeout 30 --name app server` waits up to 30 seconds after SIGINT. Use `-1` for an indefinite wait. With no settings the default is SIGTERM and 10 seconds.

`stats` and `container stats` stream CPU, memory, network, block I/O and thread counts. Use `--no-stream` for one sample, `-a` to include inactive containers, `--no-trunc` for full IDs and `--format` for JSON or templates.

Bocker prefers dedicated cgroup v2 counters. When unavailable, it estimates usage from live processes. Shared pages may count twice and exited tasks drop out of these estimates. Shared or unreadable network namespaces show zero traffic.

`attach` and `container attach` follow new output from a detached execution, writing the workload's stdout and stderr to the client's matching streams. TTY workloads use one stream, as in Docker. On a TTY, the workload terminal takes the client window size on connect and after each resize. `run -di` keeps stdin open between clients. Use `--no-stdin` for output only. The client forwards the signals it receives to the workload, except CHLD, PIPE, URG, WINCH and fault signals; use `--sig-proxy=false` to disable forwarding.

Use `bocker run -dit --name shell alpine sh` or `bocker create -it --name shell alpine sh` followed by `bocker start shell`. Connect with `bocker attach shell`. Each detached start or restart recreates interactive input when the container was created with `-i`.

On an interactive TTY, press Ctrl+P then Ctrl+Q to leave the container running. This works in `attach`, `run -it`, `start -ai` and `exec -it`. Use `--detach-keys ctrl-a,ctrl-b` on any of them for a different sequence. `attach` prints `read escape sequence` and exits with status 1 on detach; `run` and `start` exit with status 0. After `run --rm -it` detaches, the container is removed when its workload exits. Use `wait` to read the workload exit status. Non-TTY input passes through unchanged.

Try `bocker run -di --name echo alpine sh -c 'read answer && echo "$answer"'` followed by `echo hello | bocker attach echo`. Closing the client input keeps the container input open. Older executions require a new detached start before attaching.

`container ls` (also `container list` and `container ps`), `container kill` and `container wait` share their top-level implementations. Batch wait prints exit codes in argument order, skips failed references and returns a failure status if any failed.

Use `bocker logs --follow app` to print the stored output of a container and continue streaming new output until it stops. `-n 20` starts at the last 20 lines, `--since 10m` and `--until TIME` choose lines by their time, and `-t` shows the time of each line.

The output is kept without a limit. Use `bocker run --log-opt max-size=10m --log-opt max-file=3` to keep only the last 30 MB, `--log-driver local` for at most 100 MB, or `--log-driver none` to keep nothing.

Use `bocker kill app` to send SIGKILL, or `bocker kill --signal SIGUSR1 app` to send a custom signal. You can pass several container names to either form.

Use `bocker pause app worker` to suspend both containers and `bocker unpause app worker` to resume them. A rootless user needs a delegated cgroup with freezer support. Check the status with `bocker ps`.

Run `bocker container prune --filter label=stage=test --filter until=24h` to remove stopped and never-started test containers created over a day ago. Bocker asks for confirmation unless you pass `-f`. Use `--filter 'label!=keep'` to exclude containers carrying a keep label. Age filters skip legacy containers without creation timestamps. Prune reports full IDs and the size of added and modified regular files compared with the original image. Hard links count once. Allow space for an unpacked base image. A missing base makes the total unknown.

Bocker's exit statuses are those of Docker. `run` and `exec` return the status of your program, 127 if it doesn't exist and 126 if it can't run. 125 means that an option is wrong, or that Bocker itself failed in `run`. Other failures return 1.

Use `bocker wait app` to wait for a container and print its exit code. This works after the container exits as well. For several names, Bocker prints one code per line in argument order. An older stopped container needs a new start before Bocker can report its exit code.

```sh
bocker cp ./config.json app:/etc/config.json
bocker cp app:/var/log/. ./logs/
bocker cp app:/etc/config.json - > config.tar
bocker cp - app:/tmp < config.tar
```

`cp` copies to and from a running or stopped container, with its volumes and bind mounts. A source ending in `/.` copies the directory contents. Use `-L` to follow the source symlink and `-a` to keep the owners of files that go to the container. Files that arrive on your computer belong to you. `cp`, `export`, `diff` and `commit` also open files of other container users, such as the data folder of a database, if Bocker can use `newuidmap` and your subordinate IDs. The command requires Linux `openat2` support. As in Docker, it does not see what is in a tmpfs, and it does not write to a read-only mount or to the root filesystem of a `--read-only` container.

Use `bocker export app > app.tar` or `bocker export --output app.tar app` to archive the stored root filesystem, including container writes. The archive excludes external mounts and image configuration. Use `bocker import app.tar recovery:local` to create a new image from the archive.

Run `bocker diff app` to check filesystem changes. `diff` and `container diff` compare the stored root filesystem against the original local image ID. They print `A`, `C`, and `D` for additions, changes, and deletions. Live mounts and directory timestamp-only changes are excluded. Keep the base image available and allow temporary space for its unpacked contents.

Run `bocker commit -m "Save dependencies" -c 'ENV MODE=test' app dev:local` to create an image. `commit` and `container commit` append an OCI layer to the original local image, including deletion markers. They retain the effective environment, working directory and command, exclude live mounts, and print the new image ID. A tag, `--author`, `--message`, and repeated `--change` options are optional. Check the environment for secrets before sharing the image.

A running container is paused during capture and resumed afterward. If your host lacks freezer support, stop the container first or pass `--no-pause` to accept a potentially inconsistent live snapshot. The same storage requirements and filesystem limitations as `diff` apply.

```sh
bocker run -d --name worker my-image:tag sleep 300
bocker ps
bocker exec worker ls
bocker logs worker
bocker stop worker
bocker start worker
bocker inspect worker
bocker stop worker
bocker rm worker
bocker image rm my-image:tag
```

`run` and `create` pull missing named images by default. Use `--pull=always` to refresh a named image or `--pull=never` to require a local copy. Full image IDs, explicit `sha256:` prefixes, and prefixes that resolve to local IDs use the local store even with `--pull=always`.

`create` prepares an instance for a later `start`. Each instance has its own writable root filesystem. Stopping the instance preserves its changes. `run -i` forwards input, `run -it` allocates an interactive terminal, and `run --rm` removes the instance after it exits, also with `-d`. `-h NAME` sets its host name, and `--cidfile FILE` writes its ID to a file. Stdout and stderr of every run are available from `logs`, which writes each to the matching client stream. `run -it` and `start -ai` keep the workload terminal sized to the client window. `stop --time 1` sets a one-second grace period before sending SIGKILL.

## Check versions and disk space

```sh
bocker version
bocker info
bocker system df
bocker system prune
```

`version` shows the client and the engine, and `info` shows the engine's settings with counts of containers and images. `system df` shows the space that images, containers, volumes and build caches use, and how much of it can go; add `-v` for each object. All three take `--format`.

`system prune` removes stopped containers, unused networks, dangling images and unused build cache after it asks. Add `-a` to remove every image that no container uses, `--volumes` to remove unused anonymous volumes, `-f` to skip the question, and `--filter until=24h` or `--filter label=stage=test` to limit it. Named volumes stay. It does not touch the cache of `bocker buildkit`.

## Use volumes and mounts

Run `bocker volume create data` to create a local volume. A volume is a directory in Bocker's store that outlives the containers using it. To keep a volume's data in a folder of your own, as Docker's local driver allows, run `bocker volume create --opt type=none --opt o=bind --opt device=/path/to/folder data`: containers that mount `data` see that folder, an empty folder is filled from the image the first time, and `bocker volume rm data` leaves the folder alone. `--mount type=volume,source=data,target=/data,volume-opt=type=none,volume-opt=o=bind,volume-opt=device=/path/to/folder` does the same from `run` or `create`, if `data` doesn't exist yet. `bocker volume ls` lists volumes, with `-q`, `--filter dangling=true|false`, `name=`, `label=` and `driver=`, and `--format json` or a Go template such as `'{{.Name}} {{.Labels}}'`. `bocker volume inspect data` shows the mount point, labels and creation time; `-f '{{.Mountpoint}}'` prints only one of them. `bocker volume rm data` refuses a volume that a container still uses. `bocker volume prune` removes unused anonymous volumes; add `-a` to include named ones and `-f` to skip the prompt.

Use `bocker run -v data:/var/lib/app my-image` to mount a named volume, created on first use. When the volume is empty, Bocker first copies the image's files at that path into it; add `:nocopy` to skip that. `-v /cache` creates an anonymous volume, and image `VOLUME` paths get one automatically. A source that starts with `.` or contains `/` binds a host file or directory instead, such as `-v ./config.yaml:/etc/app/config.yaml:ro`. Add `:ro` to any of them for read-only access. As in Docker, `-v` creates a missing host directory, while `--mount` fails instead.

`--volumes-from api` gives a container the volumes and binds of another, and `--volumes-from api:ro` only lets it read them. `--device /dev/fuse` adds a device of your computer. The container can do with it what you can do.

`--mount` takes the same mounts as comma-separated keys: `--mount type=volume,source=data,target=/data`, `--mount type=bind,src=./site,dst=/srv,readonly` or `--mount type=tmpfs,target=/scratch,tmpfs-size=64m,tmpfs-mode=1770`. `--tmpfs /run:size=16m` mounts a memory-backed directory with `noexec`, `nosuid` and `nodev` unless you pass `exec`, `suid` or `dev`. Binds are recursive, so mounts inside the source stay visible; add `bind-recursive=disabled` to `--mount` to bind only the top directory. Mounts cannot target `/proc`, `/dev` or `/sys`.

`bocker inspect` lists a container's mounts. `bocker rm -v app` removes the container's anonymous volumes with it, and `run --rm` always does. Named volumes stay until you remove them.

## Pull and build images

```sh
bocker pull alpine:3.22
bocker tag alpine:3.22 my-alpine:local
bocker pull ghcr.io/owner/image:tag
bocker build -t my-app:local .
bocker build -f Dockerfile.dev -t my-app:dev .
bocker build --build-arg VERSION=1.2 --target runtime -t my-app:1.2 -t my-app:latest .
```

Pulls support public and private OCI and Docker V2 registries, Linux platform selection, and SHA-256 digest verification. For private images, log in before pulling. Use `bocker pull --platform linux/arm64 alpine` to add another platform of a multi-platform image to the ones you have. `create` and `run` accept the same `--platform` option: a platform that is not in the store is pulled, and `--pull=never` fails instead. The host must still be able to run the platform, because Bocker bundles no emulation.

`bocker pull -a REPOSITORY` and `bocker push -a REPOSITORY` take every tag of a repository, and `-q` prints only the name of the image. `push`, `save` and `image inspect` also accept `--platform`, and fail if the local image is for another platform.

`bocker search alpine` searches Docker Hub; `bocker search registry.example.org/team` searches another registry. Use `--limit`, `--filter stars=N`, `--filter is-official=true`, `--no-trunc` and `--format`. Registries without Docker's v1 search API, including Bocker Registry, are searched by matching repository names in their catalog.

The builder supports `FROM`, `ARG`, `RUN`, `COPY`, `ADD`, `WORKDIR`, `ENV`, `CMD`, `ENTRYPOINT`, `SHELL`, `USER`, `EXPOSE`, `VOLUME`, `HEALTHCHECK`, `STOPSIGNAL`, `LABEL`, and `ONBUILD`, with Docker's variable substitution (`$NAME`, `${NAME:-default}`, `${NAME:+value}`, `${NAME:?message}`, and `${NAME#pattern}`, `${NAME%pattern}`, `${NAME/pattern/text}` with their doubled forms). It supports named stages and `--target`, and runs only the stages that the target needs. It also supports `COPY --from`, `COPY` and `ADD` with `--chown`, `--chmod` and `--link`, `RUN --mount` (`bind`, `cache`, `tmpfs`, `secret` and `ssh`; give secrets with `--secret id=ID,src=PATH` or `env=VAR`, and agents with `--ssh default`), `RUN --network`, `ADD` of local tar archives (unpacked), URLs and Git repositories (`https://HOST/REPO.git#REF:FOLDER`, on Linux with `git` installed), `--build-arg`, `--label`, several `-t` (or none, for an untagged image), shell and JSON forms where applicable, and `.dockerignore` with Docker's rules (`**/*.log` for every folder). `bocker build -f - .` reads the Dockerfile from stdin, and `-q` prints only the image ID. Bocker pulls missing base images. `RUN` uses the bundled OCI runtime. It defaults to an isolated network. Use `--network host` when a build step needs the host network.

The builder keeps the changes that each `RUN`, `COPY`, `ADD` and `WORKDIR` step made, and uses them again while the step and everything before it stay the same. It compares the contents and permissions of files, not their times. `Using cache: Step ...` marks each step it skipped. `--no-cache` runs every step again; use it when a `RUN` step fetches something that changed elsewhere. `RUN` depends on `ENV`, `USER`, `WORKDIR`, `SHELL` and declared build arguments, but not on `LABEL` or `CMD`, on secrets, or on what a cache mount holds. Past 10 GB, the changes used least recently go first.

If a `COPY` or `ADD` reads 1 GB or more from the build context, the builder warns before it starts and names the largest part. List what the image doesn't need, such as `.git`, `node_modules` or disk images, in `.dockerignore`. Files that are mostly empty space, such as disk images, count and are stored at their full size.

`RUN --mount=type=cache` keeps its caches under `BOCKER_HOME/build-cache` between builds, beside the cached steps. `bocker builder prune` removes the steps, and the caches no build is using; add `-f` to skip the question and `--filter until=24h` or `--filter id=ID` to choose.

## Log in and push images

```sh
printf '%s\n' "$REGISTRY_PASSWORD" | bocker login registry.example.org --username "$REGISTRY_USER" --password-stdin
bocker tag my-app:local registry.example.org/team/my-app:1.0
bocker push registry.example.org/team/my-app:1.0
bocker pull registry.example.org/team/my-app:1.0
bocker logout registry.example.org
```

Bocker supports Basic authentication and Bearer token challenges. `login` accepts passwords or registry access tokens through stdin. `logout` removes the saved login.

`login` saves the password in the credential store of your system, as Git does:

| System | Store | Entry |
| --- | --- | --- |
| macOS | Keychain | `Bocker`, with the registry's address as the account |
| Windows | Credential Manager, under **Generic Credentials** | `bocker:` and the registry's address |
| Linux desktop | Secret Service, such as GNOME Keyring or KWallet, through `secret-tool` (package `libsecret-tools` or `libsecret`) | `Bocker login for` and the registry's address |

- **No store:** on a server or over SSH there may be none. `login` then warns, says why, and saves the password as readable text in the owner-only `registry-auth.json` in the Bocker data directory. `BOCKER_CREDENTIAL_STORE=file` chooses this file without a warning. If a store is there but refuses, such as a locked one, `login` fails and saves nothing.
- **Logins from before 0.36.0** stay in the file and keep working. Run `bocker login` again to move one to the store.
- **macOS and Windows:** the password stays outside the Bocker VM. The VM asks for it only while a command of yours needs it. This needs the VM image of 0.36.0 or newer. `bocker machine rm` forgets which logins there were, so log in again after it. The **VM shell** of `bocker ui` can't reach the store.
- **macOS can ask for your permission** after an update of Bocker, because the keychain sees a changed program. Choose **Always Allow**.
- As with Git, other programs that run as you may be able to read the store. It protects the password in backups and copies of your files.

When Bocker has no saved login for a registry that requests authentication, it reads the Docker client configuration (`$DOCKER_CONFIG/config.json`, or `~/.docker/config.json`). It uses the registry's `credHelpers` entry, then `credsStore`, then plaintext `auths`, and runs helpers as `docker-credential-<name> get`. A helper that reports no credentials leaves the request anonymous. Identity tokens are not supported. `login` and `logout` change only Bocker's own logins, also in the credential store, and never Docker's.

`push` and `image push` publish a tagged OCI image. Bocker keeps the original image ID, skips blobs already in the target repository, and publishes the manifest after all blobs are available. Upload sessions use the same registry origin. Bocker uses HTTPS with system certificate verification by default. Use `--insecure-registry` with `login`, `pull`, or `push` for a plain HTTP registry on loopback.

### Publish a multi-platform image

Push each platform image to the same repository, then combine them into a manifest list:

```sh
bocker push registry.example.org/team/app:amd64
bocker push registry.example.org/team/app:arm64
bocker manifest create registry.example.org/team/app:1.0 \
  registry.example.org/team/app:amd64 registry.example.org/team/app:arm64
bocker manifest annotate --variant v8 registry.example.org/team/app:1.0 registry.example.org/team/app:arm64
bocker manifest push --purge registry.example.org/team/app:1.0
```

`manifest create` reads each manifest and its image config from the registry and records the platform. Use `--amend` to add entries to an existing list. `manifest inspect` prints a local list as an image index, or the registry's manifest when no local list exists. Add `-v` to see the platform and manifest of each image. `manifest push` prints the published digest; it publishes a Docker manifest list when every entry is a Docker manifest, and an OCI index otherwise. Every entry must be in the list's own repository. Use `--insecure` for a plain HTTP registry on loopback.

## Use the browser interface

```sh
bocker ui
```

Your browser opens a dashboard. On macOS and Windows, it shows whether the Bocker VM runs, with a button to start or stop it. From the page you can:

- Run, start, stop and delete containers, follow their logs, open a terminal in them, and see how much CPU and memory they use.
- Pull and delete images, and search Docker Hub.
- Create and delete volumes and networks.
- See the images in your [local registry](#run-a-local-registry), and delete tags.
- On macOS and Windows, see, start and stop the Bocker VM, and open a shell inside it.
- Look up a command: **CLI reference** opens the help of every command in a new tab, with a search box.
- Ask for help: **Diagnostics** has a report to copy, with what `bocker info` says and the versions of Bocker, your system and your browser. Your computer's name and your user name are hidden in it.

The page is at `http://127.0.0.1:7070`, and only on this computer. Press Ctrl+C in the terminal to stop it. The Bocker VM and your containers keep running, also when you close the page.

- **Another port:** use `--port 7171`, or set `BOCKER_UI_PORT`.
- **Your registry:** the page looks on port 5000. If `bocker registry serve` uses another port, set `BOCKER_REGISTRY_PORT` for both commands. It can use HTTP, or [HTTPS with `--https`](#use-https-on-this-computer). One with a certificate of your own doesn't show.
- **Your registry's accounts:** **Forgot it?** on the sign-in card sets a new password, without asking for the old one. So anyone who can use this page can do that, as anyone who can use your terminal can. The gear has **Help on the sign-in page**, which moves the help button.
- **No browser on this machine:** `--no-open` prints the address instead. It works once, within five minutes. Run `bocker ui` again for another.
- **From another program:** `--json` prints one line, such as `{"reused":false,"url":"http://127.0.0.1:7070/#…"}`, and doesn't open the browser. `reused` says that a `bocker ui` that already runs serves the page. With `--exit-with-stdin`, the interface ends when its standard input closes.
- **If `BOCKER_HOST` is set:** the page shows the Bocker VM of this computer if `BOCKER_HOST` names that one. For any other address, `bocker ui` stops with an error. Run `unset BOCKER_HOST`, or remove it from your shell's startup file.
- **Your folders:** a container that you run from the page gets none of them, unless you add them in the Run dialog. Bocker asks again before it shares your whole home folder.

- **Terminal in a container:** the **Terminal** tab on a container's page runs `bash` or `sh` in it, as the container's user. The container must run and have a shell. The terminal ends when you close the page.
- **VM shell:** it runs as the VM's user `bocker`, not as root. It can read and change your home folder (on Windows, your drives), so it asks first. It ends when you close the page. A command that you put in the background can go on until the VM stops. After you update Bocker, a VM from before 0.35.0 has no shell until you update the VM too; the page says how.
- **Theme:** the gear has **Lights Out** (the default), **Lights Out Green**, **Lights Out Mint**, **Evergreen** and **Panes**. Each browser remembers its own choice.
- **High contrast:** a switch behind the gear draws a thin line around every part and makes text stronger, in every theme.
- **Amount of contrast:** a slider makes text and lines stronger, or lines fainter. It works with high contrast off or on.
- **Brightness of the light page:** a slider behind the gear dims light mode, and keeps text readable.
- **Light or dark:** each theme has both, and follows your system. The button at the top switches it, and the gear has **Light**, **Dark** and **Same as the system**.
- **Keyboard shortcuts:** the Panes theme has them. The bar at the bottom lists those that work now, such as `j` and `k` to choose a row, `s` to stop or start its container and `l` for its log. Press `?` for all of them.
- **Terminal colors:** the VM shell matches the theme of the page. To change that, use the menu above the terminal or the settings: **Always dark** has the dark colors of your theme on a light page too. Or select **Customize…** to make your own.
- **Menu:** the button at the top of the list of sections folds it to a strip of icons, and unfolds it.

You can also write your themes in a file, `terminal.json` in Bocker's data folder. That is `$BOCKER_HOME`, or else `~/.local/share/bocker` on macOS and `%LOCALAPPDATA%\bocker` on Windows. To use another file, put its path in `BOCKER_UI_TERMINAL_PATH`. The page reads the file again when you come back to it.

```json
{
  "theme": "Night",
  "fontSize": 15,
  "fontFamily": "JetBrains Mono, monospace",
  "cursorStyle": "bar",
  "cursorBlink": false,
  "themes": {
    "Night": {
      "extends": "Nord",
      "background": "#101418",
      "brightBlue": "#7cc7ff"
    }
  }
}
```

All settings are optional.

| Setting | Values |
| --- | --- |
| `theme` | One of your themes, or a built-in one: `Match the app` (the default), `Always dark`, `Bocker`, `Dracula`, `High contrast`, `Light`, `Nord`, `Solarized dark`, `Solarized light` |
| `fontSize` | 8 to 40 |
| `fontFamily` | Fonts that your computer has, in order of preference |
| `cursorStyle` | `block`, `bar` or `underline` |
| `cursorBlink` | `true` or `false` |
| `themes` | Your themes, by name. Colors have the form `#rrggbb`. |

A theme can set `background`, `foreground`, `cursor`, `cursorAccent`, `selectionBackground`, `selectionForeground`, and the colors that programs use: `black`, `red`, `green`, `yellow`, `blue`, `magenta`, `cyan`, `white`, and the same with `bright` in front, such as `brightRed`. Colors that you leave out come from the built-in theme that `extends` names, or from `Bocker`.

If the file has a mistake, the page says where, uses the default look, and doesn't change the file.

Other websites, other users of the computer and pages from your containers can't use the interface, because each page gets a key of its own. A harmful program or browser extension that runs under your own account can still do what you can do.

## Run a local registry

Create a registry account and start the server in the foreground:

```sh
printf '%s\n' "$REGISTRY_PASSWORD" | bocker registry user add alice --password-stdin
bocker registry serve
```

If you forget the password, set a new one. The old one stops working at once, and your images and grants stay. `bocker ui` can do it too: go to **My registry** and choose **Forgot it?**

```sh
printf '%s\n' "$REGISTRY_PASSWORD" | bocker registry user password alice --password-stdin
```

Open `http://127.0.0.1:5000` and sign in with that account. The dashboard lets you search repositories, select or delete tags, view platform, size, labels, and digests, and copy pull commands. It has the same themes as `bocker ui`, and light or dark follows your system. The button at the top right switches light and dark, and the gear beside it has the settings.

Set `BOCKER_REGISTRY_PORT` from the shell to change the port. The explicit `--port` flag takes precedence.

```sh
BOCKER_REGISTRY_PORT=5500 bocker registry serve
```

The default server listens on IPv4 loopback over HTTP and persists the registry under `BOCKER_HOME/registry`. Server account passwords are stored as Argon2id hashes. On HTTP, accounts that have never been assigned a repository grant have access to all repositories. Stop the foreground server with Ctrl+C and restart it with the same data directory to keep your images.

Push a local image from a second terminal:

```sh
registry=127.0.0.1:5000
image="$registry/team/my-app:dev"
printf '%s\n' "$REGISTRY_PASSWORD" | bocker login "$registry" --username alice --password-stdin --insecure-registry
bocker tag my-app:local "$image"
bocker push --insecure-registry "$image"
```

### Use HTTPS on this computer

The registry uses HTTP unless you ask for HTTPS. Only programs on this computer can reach it, so HTTP doesn't send your password over a network. HTTPS helps with tools that refuse HTTP.

```sh
bocker registry https setup
bocker registry serve --https
```

`setup` makes a certificate for `localhost`, `127.0.0.1` and `::1`. It is valid for 820 days. Then it lists where it can add the certificate, and asks you first:

| System | Where | It asks for |
| --- | --- | --- |
| macOS | Your login keychain, for websites only | Your password |
| Windows | Your own trusted root certificates | A yes |
| Linux | The system's certificates, and those of Chrome, Chromium and Firefox | Your password, through `sudo` |

Open `https://127.0.0.1:5000`. Bocker's own commands trust the certificate also if you say no, and need no `--insecure-registry`:

```sh
bocker pull 127.0.0.1:5000/team/my-app:dev
```

- **See what trusts it:** `bocker registry https status`. It also shows the file `ca.pem`.
- **Undo it all:** `bocker registry https remove` stops trusting the certificate and deletes it. On macOS and Windows, it starts the Bocker VM to delete the copy there.
- **When it expires:** run `setup` again. It makes a new one and removes the old one.
- **In a script:** `--yes` agrees without a question. `--no-trust` only makes the certificate.
- **Browsers on Linux** have their own lists. Bocker needs `certutil` for them, from the package `libnss3-tools` or `nss-tools`. A browser that you never opened has no list yet, so open it once and run `setup` again.
- **Containers** have their own list too, and don't trust the certificate. They also can't reach the registry on your computer's `127.0.0.1`. To share the registry with them, see the next section.
- **Node.js, Python and Java** often use a list of their own. Give them `ca.pem`, for example with `NODE_EXTRA_CA_CERTS`.

**Is this safe?** A tool that makes trusted certificates usually keeps a signing key on your disk, and whoever steals it can pose as any website to you. Bocker uses a new signing key once and never writes it to disk. The certificate that you trust is also limited to the three names above. The key that stays is the registry's own, in `BOCKER_HOME/registry/https`, readable only by you. On macOS and Windows, the VM gets a copy when the registry starts.

### Share a registry over HTTPS

Provide a PEM certificate chain with the server certificate first and its PEM private key. The certificate must match the address clients use. The server requires TLS when binding outside loopback.

```sh
bocker registry user grant alice team/my-app --role admin
bocker registry serve --listen 0.0.0.0 --tls-cert server-chain.pem --tls-key server.key
```

Connect using the certificate's hostname or IP address and the configured port. The dashboard uses the same HTTPS address. Trust the issuing CA on each client. On Linux, Bocker can also read a private CA from a PEM file specified with `SSL_CERT_FILE`.

```sh
registry=registry.example.com:5000
export SSL_CERT_FILE=/path/to/registry-ca.pem  # For a private CA
printf '%s\n' "$REGISTRY_PASSWORD" | bocker login "$registry" --username alice --password-stdin
bocker pull "$registry/team/my-app:dev"
```

HTTPS requires explicit grants for all repository access. Grant commands apply immediately to the OCI Distribution API and dashboard. Each grant applies to exactly one repository.

| Role | Repository permissions |
| --- | --- |
| `read` | Browse and pull images |
| `write` | Browse, pull, and push images |
| `admin` | Browse, pull, push, and delete tags |

Run `bocker registry user revoke alice team/my-app` to remove a grant. Revoking the final grant leaves the account with no repository access, including on loopback HTTP.

### Delete tags and reclaim storage

With permission to delete tags, select a tag in the dashboard, choose **Delete tag**, and confirm. Registry clients can also send an authenticated `DELETE /v2/<repository>/manifests/<tag>`. Other tags continue to work. Use a tag to keep an image available after garbage collection if you pull it by digest.

Stop the registry before running either garbage collection command. Run them with the same `BOCKER_HOME` used by the server.

```sh
bocker registry gc --dry-run
bocker registry gc
```

The dry run reports how many files and bytes can be reclaimed. Garbage collection keeps manifests, indexes, configs, and layers reachable from any remaining tag, and preserves unfinished upload sessions. It can remove untagged manifests and completed blobs that have yet to be referenced by a tagged image.

## Publish ports

```sh
bocker run -d --name web -p 8080:80 -p 5353:53/udp my-app:local
bocker port web
bocker port web 53/udp
```

`-p 8080:80` listens on host loopback and forwards to TCP port 80 in the container. Add `/udp` to forward UDP datagrams instead; each client gets its own flow, which closes after 90 seconds without a reply. Use `-p 0:80` to assign a free host port, or `-p 0.0.0.0:8080:80` to listen on all IPv4 interfaces. The relay closes when the container exits.

Ranges publish several ports at once: `-p 8000-8002:80-82` maps each port to its partner, and `-p 9000-9010:80` takes the first free host port in the range. `-P` publishes every port the image declares with `EXPOSE`, plus any added with `--expose 4000-4001/udp`, on free loopback ports; `bocker port web` shows where they landed. Unlike Docker, `-p` without an IP and `-P` listen on loopback rather than all interfaces. Set `BOCKER_PUBLISH_ADDRESS=0.0.0.0` (or `::` for IPv6) to change that default for `-p`, `-P` and Compose `ports`; an IP written in a `-p` value always wins. The address is saved when the container is created, so recreate a container to change it. SCTP is not supported. See [Docker deviations](https://github.com/sugatoray/bocker/blob/master/meta/DOCKER_DEVIATION.md) for other differences from Docker. Published containers need a Linux kernel with pidfd namespace support.

## Use networks

```sh
bocker network create app
bocker network create --subnet 10.30.0.0/24 backend
bocker run -d --name api --network app --network-alias service my-api:local
bocker network connect --ip 10.30.0.10 backend api
bocker network inspect app
```

A network records which containers belong to it and gives each one an address. Bocker takes the next free subnet from 172.18.0.0/16 onward unless you pass `--subnet` and optionally `--gateway`. `--ip-range 10.30.0.128/25` gives containers addresses from that part of the subnet only, and `--aux-address router=10.30.0.2` keeps one address from them. `--ip` picks an address and works only on networks with a subnet you configured. `--network name=app,alias=service,ip=10.30.0.9` gives the settings together with the network, as in Docker. `network ls` accepts `-q`, `--no-trunc`, `--format` and the `name`, `id`, `label`, `driver`, `type=custom|builtin` and `dangling` filters. `network inspect -f '{{.Id}}' app` prints one field. `network disconnect` removes a membership; `network rm` and `network prune` skip networks that still have members. Only the `bridge` driver is accepted, and `host` and `none` are predefined.

Each start writes a read-only `/etc/hosts` with the container's hostname on each of its addresses, and an `/etc/resolv.conf` that points at Docker's resolver address, `127.0.0.11`. A mount you give for either path wins. `--dns`, `--dns-search`, `--dns-option` and `--add-host HOST:IP` (or `HOST=IP`, with `host-gateway` for the host's address) work as in Docker, also in Compose: on a user-defined network the resolver at `127.0.0.11` forwards that container's outside names to its `--dns` servers, and on `none` or `host` the servers go straight into a generated `resolv.conf`. Bocker refuses `--privileged` and `--cap-add SYS_ADMIN`, `NET_ADMIN` or `ALL` on a user-defined network, because members will share one user namespace. Use `--network none` or `host` for such a container.

Containers on the same user-defined network reach each other, and containers on different networks don't. Each one resolves the others by container name, network alias (Compose service names included) and 12-character short ID through `127.0.0.11`; other names go to the host's resolvers. `network connect` and `disconnect` change a running container's networks in place. A container on several networks reaches the outside through the one with the highest `network connect --gw-priority`, or the first by name. Published ports work from networked containers as before.

Rootless containers can't share a network namespace without also sharing its user namespace, so every container on a user-defined network runs in one user namespace, owned by a helper process that Bocker starts on demand and that exits a minute after the last networked container stops. Non-root container users on a network need `newuidmap` and `newgidmap` (the `uidmap` package). Members of a network that isn't `--internal` can use TCP and UDP to the outside, which the helper relays from the host (it needs `nft`); `ping` doesn't work there, so use `--network host` for it. See [Docker deviations](https://github.com/sugatoray/bocker/blob/master/meta/DOCKER_DEVIATION.md).

## Run a Compose project

```yaml
services:
  web:
    build: .
    ports: ["8080:80"]
    environment:
      MODE: development
```

```sh
bocker compose config
bocker compose up -d --build
bocker compose ps
bocker compose logs -f web
bocker compose exec web sh
bocker compose run --rm web npm test
bocker compose restart web
bocker compose cp web:/app/report.txt .
bocker compose push
bocker compose stop
bocker compose down
```

`compose config` checks the files and prints the project with its variables, paths and defaults filled in, or only a part of it, such as `--images` or `--services`. Add `--dry-run` to another command to see what it would do, without doing it: `bocker compose --dry-run up`.

`compose ps` lists the containers that run, and with `-a` all of them. `compose logs`, `images`, `port`, `top`, `stats`, `events`, `volumes` and `wait` also look at the containers of a project, and `compose ls` lists all projects. They take the options of Docker.

Without `-d`, `compose up` stays attached: it shows each service's output with its name in front, and stops the services when you press Ctrl+C (press it again to kill them). `--abort-on-container-exit`, `--abort-on-container-failure` and `--exit-code-from SERVICE` end it with a container, which suits test runs. `compose up --wait` returns when the services run and are healthy, or fails if one is not; `--wait-timeout 60` limits the wait. `compose start` has both options too. `compose run` starts the service's dependencies and then a new container for one command; `compose exec` runs a command in the running container. Both use a terminal when there is one (`-T` turns that off).

With `develop.watch` in the file, `bocker compose watch` or `bocker compose up --watch` follows your files while you work: it copies what changes into the containers (`sync`), builds the image again (`rebuild`) or restarts the service (`restart`).

```yaml
services:
  web:
    build: .
    develop:
      watch:
        - {action: sync, path: ./src, target: /app/src}
        - {action: rebuild, path: package.json}
```

Run `up` again after a change: it replaces the containers of the services that changed, and their volumes keep their data. `create` and `start` do the two halves of `up`, `pause`, `unpause` and `kill` act on what runs, and `rm` removes stopped containers. `down --remove-orphans` also removes the containers of services that the file no longer has.

`bocker compose up -d --scale web=3` or `bocker compose scale web=3` gives a service several containers, and so do `scale` and `deploy.replicas` in the file. `exec`, `cp`, `logs`, `port` and the commands below take `--index 2` to choose one of them. Publish a range of ports for such a service, such as `8080-8082:80`.

`compose cp` copies files between a service's container and your computer, or a tar archive with `-`. `compose export` writes all its files as an archive, `compose commit` makes an image of them, and `compose attach` shows its output and returns its exit status. `compose push` publishes the images of services that have both `image` and `build`; `--include-deps` adds their dependencies, and `--insecure-registry` allows plain HTTP for a registry on loopback.

Use `-f` to select a Compose file and `-p` to select a project name (after `run`, `-p` publishes a port, and after `commit` it pauses, as in Docker). Bocker supports image and build services (`build` takes `args`, `target`, `secrets`, `dockerfile_inline` and the other settings of `bocker build`, and `compose build` takes the services to build), container commands, environment variables, directory bind mounts, named volumes (stored as `<project>_<volume>` volumes, with older Compose volume data moved in on the next `up`; `driver_opts: {type: none, o: bind, device: /PATH}` makes one a host folder), the long form of `volumes`, `secrets` and `configs` from files, variables or `content`, startup dependencies, project networks (a `<project>_default` network plus declared `networks` with `aliases`, `ipv4_address` and `ipam`, removed by `down`), volumes and networks with a `name`, `labels` or `external: true`, TCP and UDP ports, `restart` policies, `healthcheck` settings (`test`, `interval`, `timeout`, `retries`, `start_period`, `start_interval` and `disable`), and the settings that are also options of `bocker run`, such as `labels`, `hostname`, `tmpfs`, `ulimits`, `logging`, `init`, `devices`, `sysctls`, `mem_limit`, `read_only`, `user` and `stop_grace_period`. In `deploy`, `replicas`, the limits of `resources` and the `restart_policy` count. `compose up -d --force-recreate` applies edited service settings to existing containers. `compose down` keeps named volume data. Add `--volumes` to remove it. A `privileged` service, or one that adds `SYS_ADMIN` or `NET_ADMIN`, needs `network_mode: none` or `host`, because services otherwise join a project network.

A Compose file can use variables, wait for its dependencies and keep optional services behind profiles:

```yaml
services:
  web:
    image: example/web:${TAG:-latest}
    env_file: web.env
    depends_on:
      db: { condition: service_healthy }
      migrate: { condition: service_completed_successfully }
  db:
    image: example/db
    healthcheck: { test: [CMD, db-ready], interval: 2s }
  migrate:
    image: example/web:${TAG:-latest}
    command: migrate
  admin:
    image: example/admin
    profiles: [tools]
```

```sh
TAG=1.4 bocker compose up -d
bocker compose --env-file staging.env config
bocker compose --profile tools up -d
```

Variables come from your shell, then from `.env` beside the Compose file, or from the files you pass with `--env-file`. `${NAME:?message}` stops with an error when the variable is missing. Write `$$` for a literal dollar sign. `COMPOSE_FILE`, `COMPOSE_PROJECT_NAME` and `COMPOSE_PROFILES` set the defaults for `-f`, `-p` and `--profile`. `up` fails when a dependency becomes unhealthy or exits with an error.

Repeat `-f` to merge several files, each over the ones before it, or list them in `COMPOSE_FILE` with `:` between them. Without either, Bocker looks for `compose.yaml`, `compose.yml`, `docker-compose.yml` and `docker-compose.yaml` in the current folder and then in its parents, and merges `compose.override.yml` over it when there is one. `!reset` removes a value from an earlier file and `!override` replaces it instead of merging:

```sh
bocker compose -f compose.yaml -f compose.ci.yaml up --exit-code-from test
```

Split a project into files with `include`, and take the settings of a service from another file with `extends`:

```yaml
include:
  - monitoring/compose.yaml

services:
  web:
    extends: {file: common/base.yaml, service: base}
    ports: ["8080:80"]
```

Relative paths in such a file start from its own folder. An included file also uses the `.env` beside it, below your variables.

Put settings that several services share in an `x-` field, and merge them with `<<`. A service's own keys win:

```yaml
x-common: &common
  image: example/web:1.4
  restart: unless-stopped

services:
  web:
    <<: *common
    ports: ["8080:80"]
  worker:
    <<: *common
    command: work
```

## Develop in a local project

From a project directory, run a shell or a build command from an already loaded image:

```sh
bocker workspace -- node:22 sh
bocker workspace -- node:22 npm test
bocker workspace --read-only -- node:22 ls
```

The current directory is mounted at `/workspace`, and edits persist to the host. `--workdir /app` changes the mount point. `--keep` retains the container when it exits. A terminal is allocated when stdin and stdout are terminals. Use `--no-tty` to disable allocation. The mount exposes that directory to the image. Use images you trust.

Bocker keeps its data under `$XDG_DATA_HOME/bocker` or `~/.local/share/bocker`. Set `BOCKER_HOME` to use another private directory.

If you used Crateport, Bocker can use your existing data in place. It honors `CRATEPORT_HOME` when `BOCKER_HOME` is unset, or uses the old default directory if the new one does not exist.

## Serve the Docker Engine API

```sh
bocker system service &
export DOCKER_HOST=unix://$XDG_RUNTIME_DIR/bocker/docker.sock
docker version
docker run -d --name web alpine sleep 60
docker ps
docker rm -f web
```

`bocker system service` serves the Docker Engine API on a Unix socket that only you can open (`-H unix:///PATH` picks another path). It can run on demand: started by systemd socket activation it serves on the socket systemd passes, and `--idle-timeout 10m` makes it exit after ten minutes with no open connection. `bocker system service --install` sets that up with systemd user units (`bocker.socket` on the default socket, `bocker.service` exiting after 10m idle), so the first `docker` command starts Bocker; `--uninstall` removes them. On the default socket it also creates the Docker context `bocker`, so `docker context use bocker` points the Docker CLI at Bocker without setting `DOCKER_HOST`; it never switches your context itself. It answers `docker version` and `docker info`, lists and inspects images, containers, networks and volumes (`docker images`, `ps`, `inspect`, `history`, `network ls`, `volume ls`, `system df`), changes them (`docker run -d`, `create`, `start`, `stop`, `restart`, `kill`, `pause`, `rm`, `rename`, `update`, `wait`, `tag`, `rmi`, the prunes, and the `network` and `volume` commands), and streams (`docker run` in the foreground, `run -i --rm`, `start -a`, `logs -f`, `exec`, `pull` with progress, `import` and `events`). It moves images too: `docker save`, `load`, `login`, `push` and `commit`, and `docker build`: with BuildKit once `bocker buildkit start` runs it (below), or with the classic builder (`DOCKER_BUILDKIT=0 docker build -t NAME .`, with `--build-arg`, `--label`, `--target` and `-q`). Docker Compose v2 works through it for `up -d`, `ps`, `logs` and `down` ([design](https://github.com/sugatoray/bocker/blob/master/docs/design/engine-api.md)). It reports API version 1.50, and newer Docker clients adjust to it.

`bocker events` shows what happened to containers, images, networks and volumes, and the commands run with `exec`, as `docker events` does. Every change is written to a log in the store, so `bocker events --since 10m` (or a timestamp) shows the past too; without `--until` it keeps following. `--filter` takes Docker's filters (`type=container`, `container=web`, `network=blue`, `event=die`, `label=team`), and `--format json` or a Go template such as `'{{.Action}} {{.Actor.Attributes.name}}'` changes the output. `docker events` through `bocker system service` reads the same log.

### Rootless BuildKit for docker build

```sh
npm install --global @bocker/buildkit
bocker system service &     # also creates the Docker context bocker
bocker buildkit start
docker context use bocker    # once; or pass --builder bocker each time
docker build -t NAME .
bocker buildkit info
bocker buildkit stop
```

Or let `docker build` start BuildKit itself: `bocker buildkit serve --idle-timeout 10m &` listens on BuildKit's socket and starts `buildkitd` on the first build, stopping it after ten idle minutes. With systemd, `bocker system service --install` (run once BuildKit's package is installed) sets this up for both the Engine API and BuildKit, so nothing needs starting by hand.

The Bocker VM runs BuildKit on vsock port 2376, and `bocker buildkit serve --forward vsock://CID:2376` on the host (the default when `BOCKER_HOST=vsock://CID:PORT` is set) listens on BuildKit's usual socket, registers the builder `bocker` there and relays each build to the VM. With `bocker system service --forward` beside it, `docker build` builds in the VM and the image lands in the VM's store.

With BuildKit, `docker build` and `docker compose build` work through `bocker system service` without `DOCKER_BUILDKIT=0`. It comes as a separate npm package for Linux, installed only when you want it (it's about 45 MB), and needs cgroup v2 and subordinate user IDs. `bocker buildkit info` shows which `buildkitd` and `rootlesskit` Bocker found, where from, and their versions, with a note when a version differs from the one Bocker is tested with. Bocker takes each binary from `BOCKER_BUILDKITD_PATH` or `BOCKER_ROOTLESSKIT_PATH` if set, then the installed package (which must match Bocker's version), then `PATH`. When nothing is found it says how to install the package. `bocker buildkit start` runs `buildkitd` in the background as you, inside a user namespace set up by RootlessKit, with Bocker's youki running the build steps; it serves on `$XDG_RUNTIME_DIR/bocker/buildkitd.sock` and logs to `buildkit/buildkitd.log` in Bocker's data directory. `bocker buildkit info` then shows its PID and socket, and `bocker buildkit stop` stops it. `start` also registers it with `docker buildx` as the builder `bocker`, which loads each image into Bocker. `bocker system service` creates the Docker context `bocker` for its socket, but doesn't switch to it: after `docker context use bocker` (or with `docker --context bocker ...`), plain `docker build` uses Bocker's BuildKit, whichever of the two commands you ran first. Outside that context, pick it with `docker build --builder bocker` or `BUILDX_BUILDER=bocker`. Bocker never makes it the builder of your other contexts. Without `docker buildx`, `start` prints the command to register it yourself.

## Compatibility

Containers without an explicit network option use an isolated network namespace and have no outbound network. `--network host` opts into sharing the host's network. Containers on a user-defined network reach each other and resolve each other's names, and use TCP and UDP outside unless the network is `--internal`. The runtime maps the calling user to root inside the container, and other container users through subordinate ID ranges. With these ranges, the files of an image also have their owners, in containers, builds and new volumes.

This release supports a subset of Dockerfile and Compose syntax. BuildKit caching, `ping` from user-defined networks, and SCTP publishing are outside this release. On macOS and Windows, Bocker runs containers in the Bocker VM, which hasn't been checked end to end on real hardware yet (see Install).

## Build and test

A packager needs Rust 1.98.1 or newer with the `x86_64-unknown-linux-musl` and `aarch64-unknown-linux-musl` targets, a C compiler for each target, and the shell tools used by the release script. On an x86-64 host, `musl-gcc` serves x64 builds, and [cargo-zigbuild](https://github.com/rust-cross/cargo-zigbuild) with Zig serves arm64 cross builds. The release script checks upstream source and library digests. If `codeload.github.com` is unreachable, set `BOCKER_YOUKI_ARCHIVE_PATH` to a local copy of the youki archive; `git archive` of youki's `v0.8.0` tag through `gzip -cn` reproduces it, and the script still checks its digest. See [native dependencies](THIRD_PARTY.md).

Run these commands from `src/packages/bocker/`.

```sh
cargo test --locked
node --test ../../../tests/packages/bocker/platform_packages.cjs
node --test ../../../tests/packages/bocker/buildkit_packages.cjs
scripts/build-linux.sh x64
scripts/build-linux.sh arm64
scripts/fetch-buildkit.sh x64
scripts/fetch-buildkit.sh arm64
make -C ../../.. vm-images
BOCKER_VM_IMAGE_BUILD="x64 arm64" BOCKER_VM_IMAGE_OUT_PATH="$PWD/dist/guest" uv run pytest ../../../tests/packages/bocker/test_guest_image.py
sh ../../../tests/packages/bocker/runtime.sh "$PWD/native/linux-x64/bocker" /path/to/alpine-save.tar
sh ../../../tests/packages/bocker/workflows.sh "$PWD/native/linux-x64/bocker" /path/to/alpine-save.tar
node scripts/stage-platform-package.cjs linux-x64
node scripts/stage-platform-package.cjs linux-arm64
npm pack ../../platform-packages/bocker-linux-x64
npm pack ../../platform-packages/bocker-linux-arm64
scripts/build-desktop.sh win32-x64      # or win32-arm64
node scripts/stage-platform-package.cjs win32-x64
npm pack ../../platform-packages/bocker-win32-x64
npm pack
node scripts/stage-buildkit-package.cjs main
node scripts/stage-buildkit-package.cjs linux-x64
node scripts/stage-buildkit-package.cjs linux-arm64
npm pack ../../platform-packages/bocker-buildkit
npm pack ../../platform-packages/bocker-buildkit-linux-x64
npm pack ../../platform-packages/bocker-buildkit-linux-arm64
```

The platform packages live in [`src/platform-packages/`](../../platform-packages/), one folder each with a hand-written `package.json` and `README.md`, and a copy of the repository's `LICENSE`. `stage-platform-package.cjs` copies the binaries and their licence notices from `native/<platform>/` into `src/platform-packages/bocker-<platform>/` and leaves the manifest alone. After changing the version or another shared field in this package's `package.json`, run `node scripts/sync-platform-packages.cjs` to copy it into every platform package and into `optionalDependencies`; it also copies the repository's `LICENSE` into this package and every platform package. It checks the binary's version when the platform matches the host. Run the runtime and workflow tests with the arm64 binaries on an arm64 host.

On a Mac, build the macOS packages the same way: `scripts/build-desktop.sh darwin-arm64` (or `darwin-x64`), then stage and pack them. `build-desktop.sh` builds the client, which leaves out the Linux engine, into `native/<platform>/`. macOS binaries link against the macOS SDK, so they build only on a Mac; the Windows binary cross-builds anywhere with cargo-zigbuild and Zig. For the macOS packages it also runs `fetch-vfkit.sh`, which downloads the vfkit release pinned in `scripts/vfkit.pins` and checks its digest. Set `BOCKER_VM_IMAGE_SHA256_X64` and `BOCKER_VM_IMAGE_SHA256_ARM64` to the VM images' `manifest.json` digests when building release binaries, so `bocker machine fetch` trusts those images. On Linux, `cargo test --locked --no-default-features --bin bocker` tests the client build, and `.github/workflows/bocker-desktop.yml` (at the repository root) runs the macOS and Windows builds and tests.

`fetch-buildkit.sh` downloads the BuildKit and RootlessKit releases pinned in `scripts/buildkit.pins`, checks their digests, and writes `native/buildkit-linux-<arch>/`. `stage-buildkit-package.cjs` copies `buildkitd` and `rootlesskit` from there into `src/platform-packages/bocker-buildkit-linux-<arch>/`, and adds the notice to `src/platform-packages/bocker-buildkit/`, which pins both. Bocker doesn't use these packages yet; starting `buildkitd` and registering it as Docker's builder come next.

`build-guest.sh` writes the VM image for macOS and Windows VMs to `dist/guest/linux-<arch>/` from Alpine packages pinned in `guest/alpine-<arch>.lock`, `native/linux-<arch>/` and `native/buildkit-linux-<arch>/`, and needs `dl-cdn.alpinelinux.org`. `scripts/boot-guest-qemu.sh x64 dist/guest/linux-x64 data.img bocker.selftest=1` boots it under QEMU with an empty raw disk file and runs its self-test.

`scripts/guest-release.py` prepares a VM image release. `list` names the Alpine source packages in the images, `fetch` bundles their corresponding sources into `bocker-vm-sources.tar` (each package's aports directory at the commit that built it and the source archives its APKBUILD names, checked against its sha512sums, plus libseccomp, which youki links), and `assemble` names the release assets as `bocker machine fetch` downloads them and prints the manifest pins the macOS and Windows clients are built with. The `Bocker VM image release` workflow runs all of it by hand and creates a draft release only when asked; see `meta/MAINTAINERS.md`.

Export an `alpine:3.22` image with `docker save` to create the runtime test fixture. The runtime test prepares a root filesystem tar from the fixture, imports it, and runs a command from the imported image. Bocker's PATH excludes Docker, Podman, and other external tools throughout the acceptance workflow.

To test OCI archive interoperability with Skopeo, run the following from the package directory.

```sh
skopeo copy docker-archive:alpine-save.tar oci-archive:alpine-oci.tar:alpine-smoke
sh ../../../tests/packages/bocker/oci_runtime.sh "$PWD/native/linux-x64/bocker" "$PWD/alpine-oci.tar"
bocker load -i alpine-oci.tar
bocker save --format oci -o bocker-oci.tar alpine-smoke
skopeo inspect oci-archive:bocker-oci.tar:alpine-smoke:latest
```

The Rust HTTPS regression tests use the OpenSSL CLI to generate disposable certificates. To exercise the registry dashboard in headless Chromium, run the browser smoke test. [uv](https://docs.astral.sh/uv/) installs Python Playwright for it:

```sh
uv run --group browser ../../../tests/packages/bocker/registry_dashboard.py "$PWD/native/linux-x64/bocker" /path/to/chromium
```

## Contributing and support

Report bugs and gaps, and ask questions, in [GitHub Discussions](https://github.com/sugatoray/bocker/discussions). Only collaborators can open issues and pull requests. Read the [contributing guide](https://github.com/sugatoray/bocker/blob/master/CONTRIBUTING.md) first.
