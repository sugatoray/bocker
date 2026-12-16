# SPEC.md — Feature Spec

What expt_create_bocker does, feature by feature. Add a section per feature when it ships — describe *what* it does and *why* it matters to a user, not the implementation detail (that belongs in code comments or `WISDOM.md`).

## Changelog convention

`CHANGELOG.md` tracks notable changes to this experiment, in [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) format with [Semantic Versioning](https://semver.org/) version numbers. It starts with an `[Unreleased]` section; add a dated, versioned section (`## [x.y.z] - YYYY-MM-DD`) once the experiment cuts an actual release/milestone worth naming.

## Bocker 0.3.0

The [feature dashboard](../feature-dashboard.html) works offline and provides a searchable checklist, area filters, feature inventory, known limitations and CSV export. Checklist completion counts each task equally.

Bocker imports Docker archives, pulls OCI images from public registries, builds images from supported Dockerfiles, and manages rootless Linux containers. It also handles supported Compose projects and publishes TCP ports. The npm package is `@sugatoray-ai/bocker` and installs the `bocker` command.

## Filesystem import and image history

`import` creates a Linux image from a root filesystem tar supplied as a local file, on stdin, or over HTTP(S). It can apply a tag, record a history message, set a platform, and apply Dockerfile config changes. `image history` selects a stored platform and displays OCI entries newest first in table, JSON, quiet, or Go-template output. Builds record Dockerfile steps and identify the actual filesystem snapshot.

## Image references

Local commands resolve Docker Hub aliases, default tags, full image IDs, and unique short IDs. Bocker preserves lookup of tags in existing stores and reports ambiguous ID prefixes.

`images` and `image ls` filter local images by reference, label, dangling status, or creation order relative to another image. They support repository and tag selection, quiet IDs, and explicit table, JSON, or Go-template output.

`rmi` and `image rm` accept several image references in one call. Valid removals still apply when another reference fails, and the command reports the failure.

`image prune` removes unused untagged images by default. `--all` includes unused tagged images. The command prompts for confirmation, supports age and label filters, and preserves images referenced by any container.

## Container configuration

`create` and `run` inherit the image stop signal. `--stop-signal` and `--stop-timeout` set per-container defaults. `stop` and `restart` accept one-time overrides. Commit preserves the effective signal.

`stats` and `container stats` stream CPU, memory, network, block I/O and thread counts. Use `--no-stream` for one sample, `-a` to include inactive containers, `--no-trunc` for full IDs and `--format` for JSON or templates.

`attach` and `container attach` follow new output from a detached execution, writing the workload's stdout and stderr to the client's matching streams. TTY workloads use one stream, as in Docker. On a TTY, the workload terminal takes the client window size on connect and after each resize. `run -di` keeps stdin open between clients. Use `--no-stdin` for output only. The client forwards the signals it receives to the workload, except CHLD, PIPE, URG, WINCH and fault signals; use `--sig-proxy=false` to disable forwarding.

Use `bocker run -dit --name shell alpine sh` or `bocker create -it --name shell alpine sh` followed by `bocker start shell`. Connect with `bocker attach shell`. Each detached start or restart recreates interactive input when the container was created with `-i`.

On an interactive TTY, press Ctrl+P then Ctrl+Q to leave the container running. This works in `attach`, `run -it` and `start -ai`. Use `--detach-keys ctrl-a,ctrl-b` on any of them for a different sequence. `attach` prints `read escape sequence` and exits with status 1 on detach; `run` and `start` exit with status 0. After `run --rm -it` detaches, the container is removed when its workload exits. Use `wait` to read the workload exit status. Non-TTY input passes through unchanged.
Foreground `run -it` and `start -ai` resize the workload terminal to the client window on start and after each resize.

The npm attachment launcher replaces itself with the native process where Node supports execve. Older Node versions relay the forwarded signal set to the child.

`container ls` (also `container list` and `container ps`), `container kill` and `container wait` share their top-level implementations. Batch wait prints exit codes in argument order, skips failed references and returns a failure status if any failed.

Container commands accept names, full 64-character IDs and unique prefixes. `inspect` returns the full ID in `container.id`. `ps` shows its first 12 characters. Ambiguous prefixes are rejected.

`rename` and `container rename` change a container name without restarting it. Its ID, files, logs and runtime state persist. The old name is available immediately.

`top` and `container top` show host process IDs and command lines for running or paused containers. They support `-eo pid,ppid,comm` and selected `ps` columns.

`start`, `stop` and `rm` accept multiple names or IDs and support the `container` aliases. Successful references print in input order. Failed targets produce a nonzero result after the remaining targets run. Attached start requires a single target.

`create` and `run` apply `--env-file` files in order, then apply explicit `-e` overrides. Bare keys read the host environment. When the host key is absent, a bare key in a file is skipped and `-e NAME` removes that variable.

`create` and `run` merge image labels with repeated `--label-file` settings and explicit `-l` or `--label` values, in that order. Inspect and commit retain the result.

## Container restart

`restart` starts created and stopped containers and restarts running containers in place. It accepts several container names, a stop signal, and a stop timeout. Container filesystem changes persist across restart.

`kill` sends SIGKILL by default or a named or numeric signal to one or more live containers.

`pause` and `unpause` freeze and resume processes in one or more containers with the runtime cgroup freezer. Paused containers remain visible in `ps` and resume before stopping.

`container prune` removes stopped and never-started containers, preserves running and paused workloads, and reports full container IDs and writable file bytes. Added or changed regular files count once per inode. Missing base images make the total unknown. It accepts `--force` and repeated `--filter` arguments for `until`, `label` and `label!=`.

Detached startup recognizes workloads that finish during the first status check. `wait` blocks until the selected containers exit and prints their exit codes. It works for attached and detached starts and can report codes after the workload has exited.

## Container logs

`logs --follow` prints stored output, streams new output from detached containers, and exits after the container stops and the final output is read.

## Container file copy

`cp` and `container cp` transfer files and directories between the host and the stored root filesystem of a running or stopped container. They preserve symlinks and hard links and accept tar streams on stdin and stdout. Option `-L` follows a symlink at the source path. Option `-a` preserves ownership within the rootless UID and GID mapping.

`export` and `container export` write the stored filesystem, including writable changes, as a tar archive. Output defaults to stdout, and `--output` writes to a file. External mounts are excluded.

`diff` and `container diff` compare the stored root filesystem against the original local image ID. They print `A`, `C`, and `D` for additions, changes, and deletions. Live mounts and directory timestamp-only changes are excluded.

`commit` and `container commit` append an OCI layer to the original local image, including deletion markers. They retain the effective environment, working directory and command, exclude live mounts, and print the new image ID. A tag, `--author`, `--message`, and repeated `--change` options are optional.

## OCI archive interchange

`load` reads OCI image-layout tar archives and selects the host platform or a requested platform. It verifies selected descriptors and layers before registering images. `save --format oci` creates an archive usable by OCI tools and preserves the original image ID.

## Authenticated registry interchange

`pull --platform OS/ARCH[/VARIANT]` selects a platform from a multi-platform image; without it, pulls select the host platform. `create` and `run --platform` treat a local image for another platform as missing: the default and `always` pull policies pull the requested platform, while `--pull=never` and explicit image IDs fail with Docker's "does not match the specified platform" message. Creation still requires a platform the host can run. `search` lists repositories from Docker Hub or a registry's v1 search API and falls back to matching names in a registry's catalog. It supports a result limit, star and official filters, untruncated descriptions and Go templates.

`manifest create [--amend] [--insecure] LIST MANIFEST...` builds a local manifest list from image manifests already in a registry, recording each manifest's digest, size, media type and config platform. `manifest annotate --os --arch --variant` changes an entry's platform. `manifest inspect` prints a local list as an image index, one entry with two arguments, or else the registry's manifest. `manifest push [--purge]` publishes the list as a Docker manifest list when every entry is a Docker manifest, otherwise as an OCI index, and prints its digest; every entry must be in the list's repository. `manifest rm` deletes local lists. Lists live in `manifests/` in the data directory.

`login --password-stdin` and `logout` manage saved credentials for registry operations. Without a saved login, registry authentication falls back to the Docker client configuration: per-registry credential helpers, the default credential store, then plaintext entries. Bocker supports public and authenticated pulls and can push a tagged, single-platform OCI image with its original image ID. Existing blobs are reused before the manifest is published.

## Local registry and dashboard

`registry serve` starts a persistent OCI registry on loopback. It reads `BOCKER_REGISTRY_PORT` and defaults to port `5000`. Users create accounts with `registry user add --password-stdin`, then sign in from CLI clients or the browser. The dashboard shows repositories, tags, platform information, and digests, and can copy pull commands.

Authenticated users can delete a single tag through the dashboard or Distribution API. With the server stopped, `registry gc --dry-run` reports reclaimable files and bytes. `registry gc` reclaims them while preserving content referenced by remaining tags and allowing unfinished uploads to resume.

Operators can provide a PEM certificate and key to share the registry and dashboard over HTTPS. They can grant and revoke read, write, and admin roles per repository. HTTPS requires explicit grants, and both the dashboard and the OCI Distribution API apply them immediately.

## Restart policies and health checks

`create` and `run` accept `--restart no|on-failure[:MAX]|always|unless-stopped`. When a detached workload exits, its monitor restarts it after a backoff that starts at 100 ms and doubles after each quick exit, up to one minute. `on-failure` restarts only after a nonzero exit and stops after `MAX` restarts. A user `stop`, a `kill` with SIGKILL or the stop signal, or `rm -f` leaves the container stopped. A manual `start` or `restart` resets `restart_count`, which `inspect` reports. `run --rm` rejects restart policies.

Health checks come from the image `HEALTHCHECK` (now also accepted by `bocker build`) or from `--health-cmd`, `--health-interval`, `--health-timeout`, `--health-retries` and `--health-start-period`, which override it one setting at a time. `--no-healthcheck` disables it. The monitor runs each check inside the container through the runtime. `ps` shows `(health: starting)`, `(healthy)` or `(unhealthy)` after `running`. `inspect` shows `health` with the status, failing streak, and the last five results. Compose services accept `restart` and `healthcheck`. Code: `src/packages/bocker/src/containers/supervision.rs`.

## Resource limits and security options

`create` and `run` accept `-m`/`--memory`, `--memory-reservation`, `--memory-swap`, `--cpus`, `-c`/`--cpu-shares`, `--cpu-period`, `--cpu-quota`, `--cpuset-cpus`, `--cpuset-mems`, `--pids-limit`, `--ulimit` and `--shm-size`, with Docker's size units and validation messages. They also accept `--read-only`, `--cap-add`, `--cap-drop`, `--privileged` and `--security-opt no-new-privileges[=BOOL]` or `seccomp=unconfined`. Containers start from no capabilities, no-new-privileges and a seccomp filter. `update` and `container update` merge new limits into the stored spec, push them to a running container with the runtime's `update`, and change the restart policy. Compose services accept `mem_limit`, `cpus`, `pids_limit`, `read_only`, `cap_add`, `cap_drop`, `privileged` and `security_opt`. Code: `src/packages/bocker/src/containers/runtime_options.rs`.

## Container users and groups

`create` and `run` accept `-u`/`--user USER[:GROUP]` and `--group-add`, and `exec` accepts `--user`. Names and numeric IDs resolve through the image's `/etc/passwd` and `/etc/group`, read without following symlinks, with Docker's rules for supplementary groups and `HOME`. The image `USER` applies by default. Container root stays the invoking user. Other IDs map through the user's `/etc/subuid` and `/etc/subgid` ranges (overridable with `BOCKER_SUBUID_FILE` and `BOCKER_SUBGID_FILE`), and need `newuidmap` and `newgidmap`. Clear errors cover unknown users and groups, missing ranges and missing tools. `exec --user` must fit the container's mapping. Compose services accept `user` and `group_add`. Code: `src/packages/bocker/src/containers/users.rs`.

## Volumes and mount options

`volume create`, `ls`, `inspect`, `rm` and `prune` manage local volumes that outlive containers. Volumes accept labels. `ls` filters by `dangling`, `name`, `label` and `driver` and prints a table, JSON or a Go template. `rm` refuses a volume a container uses. `prune` removes unused anonymous volumes, or all unused volumes with `-a`. Only the `local` driver exists. Its options make host-folder volumes: `--opt type=none --opt o=bind --opt device=/PATH` mounts that folder wherever the volume is used (filled from the image when empty, left alone when the volume is removed), and other options are refused with a message naming the supported form. `--mount type=volume,volume-opt=…` (and the API's `VolumeOptions`) creates such a volume from the container's mount, and so does a Compose volume's `driver_opts` (with `driver: local` or none); `compose up` refuses a project volume that exists with other options and says how to remove it.

`create` and `run` mount named volumes (created on first use), anonymous volumes and file or directory binds with `-v`, and bind, volume or tmpfs mounts with `--mount` and `--tmpfs`. An empty volume first receives the image's files at its mount point unless `nocopy` is set. Image `VOLUME` paths, now also accepted by `bocker build`, get anonymous volumes. `inspect` lists the mounts. `rm -v` and `run --rm` remove a container's anonymous volumes. Compose named volumes are `<project>_<volume>` volumes labelled with their project, and data from the earlier Compose layout moves into them on the next `up`. Code: `src/packages/bocker/src/volumes.rs` and `src/packages/bocker/src/containers/mounts.rs`.

## UDP publishing, port ranges and publish-all

`-p` publishes TCP or UDP (`/udp`) ports, matching host and container ranges (`8000-8002:80-82`), and a host range for one container port (`9000-9010:80`, first free port wins). UDP clients each get their own flow, which closes after 90 idle seconds. `-P`/`--publish-all` publishes the image's `EXPOSE` ports and any `--expose` ports on free loopback ports, skipping ports `-p` already covers, and is ignored with `--network host`. `port` lists mappings with their protocol and filters by `PORT[/PROTO]`. SCTP is rejected. `bocker build` expands `EXPOSE` ranges, and Compose `ports` accept ranges and `/udp`. Code: `src/packages/bocker/src/ports.rs`.

## Default publish address and Docker deviation register

`BOCKER_PUBLISH_ADDRESS` sets the address that `-p` without an IP, `-P` and Compose `ports` listen on, such as `0.0.0.0` to behave like Docker or `::` for IPv6. Loopback stays the default, an IP in a `-p` value always wins, and an invalid value fails before a container is created. The address is saved with the container when it is created. Code: `ports::default_host` in `src/packages/bocker/src/ports.rs`.

`meta/DOCKER_DEVIATION.md` lists every supported feature that behaves differently from Docker, with Docker's behavior, Bocker's, the reason, and any way to get Docker's behavior. Missing features stay in `docs/docker-cli-parity.md`.

## User-defined networks

`network create`, `ls`, `inspect`, `rm`, `prune`, `connect` and `disconnect` manage bridge-driver networks with Docker's inspect layout. A new network takes the next free subnet from 172.18.0.0/16 onward, or a `--subnet` and `--gateway` you give, and accepts labels, `--internal` and `--attachable`. `ls` supports `-q`, `--no-trunc`, `--format` and the `name`, `id`, `label`, `driver`, `type` and `dangling` filters. `host` and `none` are predefined, and networks with members cannot be removed or pruned. `create` and `run` join a network with `--network NAME` (or `--net`), `--network-alias` and `--ip`; each member gets an address shown in `inspect` and `network inspect`. Compose creates a `<project>_default` network and declared networks with service-name aliases, and `down` removes them. Members are recorded and addressed but still run in their own isolated namespace, with no name resolution. Code: `src/packages/bocker/src/networks.rs`.

## Docker-style mounts, inspect and ps

`-v` creates a missing host directory, and binds and volumes are mounted recursively; `--mount` accepts `bind-recursive=enabled|disabled`. `inspect` and `container inspect` take several containers and print a JSON array, reporting missing names as `No such object` with status 1. `ps` and `container ls` print Docker's columns (CONTAINER ID, IMAGE, COMMAND, CREATED, STATUS, PORTS, NAMES) with its status wording, such as `Up 5 minutes (healthy)` or `Exited (0) 2 minutes ago`, its command truncation and its port grouping, and accept `-q` and `--no-trunc`. Code: `src/packages/bocker/src/containers/listing.rs`.

<!--
## <Feature name>
What it does, from a user's perspective. A pointer to where it lives in the code
(`path/to/file.ext:line`) if that saves the next reader time.
-->

## Connected user-defined networks

Containers on the same user-defined network reach each other, and containers on different networks don't. Each container resolves the others on its networks by container name, network alias (Compose service names included) and short ID through `127.0.0.11`; other names go to the host's resolvers. `network connect` and `disconnect` act on running containers. Networked containers get generated read-only `/etc/resolv.conf` and `/etc/hosts`. Privileged containers, or those adding `SYS_ADMIN` or `NET_ADMIN`, are refused on user-defined networks, because members share one rootless user namespace. User-defined networks have no outbound access yet. Tested with a namespace-joining fake runtime; not yet run with the bundled youki.

## Outbound access from user-defined networks

Members of a user-defined network that isn't `--internal` exchange TCP and UDP with hosts outside Bocker's networks. Traffic reaches its destination from the host's address, as with Docker's masquerading; UDP replies come from the address the container sent to, and idle UDP flows close after 30 s (120 s once answered). DNS for outside names goes through `127.0.0.11`. An `--internal` network gives no default route. A container whose networks are all internal fails at once with "Network is unreachable" and gets SERVFAIL for outside names. A container that is also on a network with a way out uses that network. ICMP doesn't leave, so `ping` fails. Needs `nft` on the host; without it, members stay local and the holder logs why. Tested with the namespace-joining fake runtime. Code: `src/packages/bocker/src/networks/holder/outbound.rs` and `outbound/udp.rs`.

## DNS options and extra hosts

`create`, `run` and Compose services take `--dns`, `--dns-search`, `--dns-option` and `--add-host`.
- **On a user-defined network.** The container keeps `nameserver 127.0.0.11`, with your search domains and options; `ndots:0` is added unless you set `ndots`. Outside names go to your `--dns` servers.
- **Isolated or host network.** A generated `resolv.conf` lists your servers, or the host's if you gave only search domains or options.
- **`--add-host`.** Entries take `HOST:IP` or `HOST=IP`, and are appended to `/etc/hosts`. With host networking they go after the host's own entries. `host-gateway` maps to the host's address.
- **Inspect.** `inspect` shows the values.

Code: `src/packages/bocker/src/networks/files.rs`.


## One npm install on every system

`npm install --global @sugatoray-ai/bocker` works on any system. npm adds the native `bocker` and youki for the machine from `@sugatoray-ai/bocker-linux-x64` or `@sugatoray-ai/bocker-linux-arm64`. On macOS and Windows, `bocker` says that Linux containers need its managed Linux VM, which isn't available yet, suggests a Linux VM or WSL2 meanwhile, and exits with status 125. A missing Linux platform package (after `--omit=optional`) gets a message naming it. Releases are built with `scripts/build-linux.sh x64|arm64` and staged with `scripts/stage-platform-package.cjs`. Code: `src/packages/bocker/bin/platform.cjs`. Plan for the VM: `docs/design/desktop-platforms.md`.

## The bridge to a Linux guest and the guest image

`BOCKER_HOST=unix:///PATH` or `vsock://CID:PORT` makes `bocker` a client of `bocker guest-agent --listen unix:PATH|vsock:PORT`; `wsl://DISTRIBUTION` runs `bocker guest-agent --stdio` in that WSL distribution for each command. The client sends its whole command line, and the agent runs it in the guest with the same input, output, terminal size, signals (HUP, INT, QUIT, TERM) and exit status. `BOCKER_SHARES=HOST=GUEST;...` lists shared folders. The client sends its working directory as the guest sees it and rewrites absolute host paths in bind mounts, file options, build contexts, import archives and `cp`, and it refuses paths outside every share. It forwards its environment except machine-specific variables. `scripts/build-guest.sh x64|arm64` builds the reproducible guest image for macOS and Windows VMs: Alpine's kernel and pinned packages with Bocker, youki, `nft`, `uidmap` and rootless BuildKit (`buildkitd`, `buildctl` and RootlessKit from `native/buildkit-linux-<arch>/`; youki is BuildKit's worker, and the self-test builds with it), written as a kernel, an initramfs and a WSL root filesystem with checksums. The guest keeps data on a virtio disk, mounts virtiofs shares, delegates cgroups and serves the bridge on vsock port 1024. Code: `src/packages/bocker/src/bridge/`, `src/packages/bocker/guest/`, `scripts/build-guest.sh`, `scripts/guest-archive.py`. Design: `docs/design/desktop-platforms.md`.

## The Bocker VM (`bocker machine`)

On macOS and Windows, Bocker will run containers in a managed Linux VM: vfkit (Virtualization.framework) on macOS, WSL2 on Windows. `bocker machine fetch` downloads the guest image files the driver boots from (`BOCKER_MACHINE_DRIVER=vfkit|wsl`, default by system), named `bocker-guest-linux-<arch>-<file>` in the release `bocker-v<version>` (`BOCKER_GUEST_URL` names another base). The build pins the SHA-256 of `manifest.json` (`BOCKER_GUEST_SHA256` overrides it); the manifest must name this Bocker's version and the machine's platform, and each file is checked against the manifest's size and SHA-256 before it is kept in `machine/guest/<version>-linux-<arch>/`. Cached files are checked and reused. On Linux there is no machine, and `bocker machine` says so.

`bocker machine start [--cpus N] [--memory MiB] [--disk-size GiB]` starts the VM through vfkit, creating its sparse data disk on first use (defaults: half the CPUs, 4096 MiB, 64 GiB; the settings are remembered, and the disk size can't change until `rm`). The home folder is shared at the same path, and the guest's agent, Engine API and BuildKit vsock ports appear as `agent.sock`, `docker.sock` and `buildkit.sock` in the machine folder. `start` returns once the agent runs a command, or stops the VM and names its console log after `BOCKER_MACHINE_START_TIMEOUT` seconds. `stop` stops it gracefully, then forcibly after `BOCKER_MACHINE_STOP_TIMEOUT`. `status` shows the state, resources and sockets; `rm [--force]` removes the VM and keeps the downloaded image. On Windows the same commands use WSL2: `start` imports the guest's root filesystem once as the distribution `bocker`, runs its set-up (cgroup v2 for rootless containers, which WSL's own `/init` doesn't do) and waits for a command to run; `stop` terminates it, `rm` unregisters it, and `--cpus`, `--memory` and `--disk-size` are refused because `.wslconfig` sets them for all of WSL. `BOCKER_HOST=wsl://bocker` runs each command through `wsl.exe`, with the bridge protocol on the agent's standard input and output (`bocker guest-agent --stdio`). On macOS and Windows (or wherever `BOCKER_MACHINE_DRIVER` is set), a plain `bocker` command without `BOCKER_HOST` runs in the VM, starting it first if needed ("Starting the Bocker VM..." on standard error; concurrent commands start one VM; a VM that can't start fails the command with `bocker: can't start the Bocker VM: …`, status 125). `machine`, help and `--version` stay on the host. The shares are filled in: the home folder at the same path under vfkit, each Windows drive at `/mnt/<drive>` under WSL (`BOCKER_SHARES` overrides them). `system service` and `buildkit serve` forward to the vfkit VM's `docker.sock` and `buildkit.sock` by default; under WSL they say Docker tools can't reach the VM yet and ask for `--forward`. On macOS, TCP ports that listen in the guest on loopback or every address, such as ports published with `-p`, are opened at the same address and port on the Mac within half a second and relayed through the agent; they close again when the guest stops listening, and `machine status` lists them (`Forwarded ports: …`). UDP isn't forwarded. WSL forwards `localhost` itself. Code: `src/packages/bocker/src/machine.rs`, `src/packages/bocker/src/machine/vfkit.rs`, `src/packages/bocker/src/machine/wsl.rs`, and `guest/wsl-setup`, `guest/wsl-agent` and `guest/wsl.conf`.

## Docker Engine API service

`bocker system service [-H unix:///PATH]` serves the Docker Engine API on a Unix socket only the user can open (default `$XDG_RUNTIME_DIR/bocker/docker.sock`, or `docker.sock` in the store). It answers `/_ping` (GET and HEAD), `/version` and `/info` with API version 1.47, accepts version-prefixed paths from 1.24, and returns Docker's error messages for versions out of range and for unknown paths. `info` counts the store's images and containers. It serves the store read-only: `/images/json`, `/images/{name}/json` and `/history`, `/containers/json` (with `all` and the `id`, `name`, `label` and `status` filters), `/containers/{id}/json`, `/networks` and `/networks/{id}`, `/volumes` and `/volumes/{name}`, and `/system/df`, with Docker's 404 messages (`No such container: X`, `No such image: X:latest`, `network X not found`, `get X: no such volume`) and 400 `invalid filter 'K'`. `docker version`, `info`, `images`, `ps -a`, `inspect`, `history`, `network ls`/`inspect`, `volume ls`/`inspect` and `system df` work with `DOCKER_HOST` pointed at it. Lists take Docker's filters, with `name` as a regular expression for containers, and `until` for images (also in `bocker images`) and `dangling` for networks. Container documents split `Config.Entrypoint` from `Config.Cmd` and show `Config.ExposedPorts`; `/system/df` counts only a container's own changes as `SizeRw`; `RepoDigests` lists the digests a registry gave at `pull` or `push`, and images can be inspected by them. It changes the store as the CLI would: `POST /containers/create` (from Docker's body, through the CLI's own `create` flag parsing), `start`, `stop`, `restart`, `kill`, `pause`, `unpause`, `wait`, `rename`, `update`, `DELETE /containers/{id}` and `/containers/prune`; `POST /images/{name}/tag`, `DELETE /images/{name}` (refusing images containers use unless forced) and `/images/prune`; `/networks/create`, `connect`, `disconnect`, `DELETE` and `prune`; `/volumes/create`, `DELETE` and `prune`. Answers follow Docker: 201 with the new ID, 204, 304 for no change, 403, 404 and 409 with Docker's messages, so `docker run -d`, `create`, `start`, `stop`, `rm`, `rename`, `update`, `wait`, `tag`, `rmi`, the prune commands and the network and volume commands work. Container documents come from `src/containers/engine.rs`, other reads from `src/engine_api/read.rs`, and changes from `src/engine_api/write.rs`. Registry digests are kept in the store index (`digests`, by image ID). It also streams: `GET /containers/{id}/logs` (Docker's frames, or raw on a terminal; `follow`, `tail`), `POST /containers/{id}/attach` (before or after start; `logs` replay; input, ended for `StdinOnce` containers when the client closes it), `wait` with `not-running`, `next-exit` and `removed`, `HostConfig.AutoRemove`, `POST /containers/{id}/resize`, exec (`POST /containers/{id}/exec`, `/exec/{id}/start` with pipes or a terminal, or detached, `/exec/{id}/json`, `/exec/{id}/resize`), `POST /images/create` (a pull streaming Docker's per-layer progress, using a username and password from `X-Registry-Auth` in place of saved logins; loopback registries insecure; or, with `fromSrc`, an import from the request body or a URL) and `GET /events` (container create, start, die, pause, unpause, destroy; image tag, untag, delete; filters and `until`). Attach applies detach keys to any input. So `docker run` in the foreground, `run -i --rm`, `start -a`, `logs -f`, `exec`, `pull`, `import` and `events` work. It starts on demand: given a socket by systemd socket activation it serves there and leaves the socket to systemd, `--idle-timeout DURATION` exits once no connection has been open that long, and `bocker system service --install` writes and enables systemd user units (`bocker.socket` on the default socket, `bocker.service` with `--idle-timeout 10m`), so the first `docker` command starts it; `--uninstall` removes them (`src/service_units.rs`). The Engine API reaches the Bocker VM: the guest serves it on vsock port 2375 (`system service -H vsock://:2375`, kept running by the guest's init), and the host's `system service --forward vsock://CID:2375` (the default with `BOCKER_HOST=vsock://CID:PORT`) serves the Docker socket and relays each connection to it, after checking the guest answers. With `BOCKER_SHARES` it rewrites host paths in container create requests (binds and bind mounts) to the guest's, and refuses an unshared path with 400 `Mounts denied`; container inspect and lists through it show those bind sources as host paths again. It points Docker socket mounts (`-v /var/run/docker.sock:…`, or its own socket) at the guest's own Engine API socket, `/run/bocker/docker.sock`, which the guest serves beside vsock (`-H` repeats), so containers that drive Docker work through the VM as in Docker Desktop. Code: `src/packages/bocker/src/engine_api.rs` and `src/engine_api/`. Plan: `docs/design/engine-api.md`.

`bocker build` follows Docker's classic builder: `ARG` before and after `FROM` with defaults and `--build-arg` (global arguments reach `FROM` and stages that declare them again; `RUN` sees declared arguments and the proxy ones), variable substitution (`$NAME`, `${NAME}`, `${NAME:-x}`, `${NAME:+x}`, `${NAME:?message}`, and the forms without the colon) in `FROM`, `ARG`, `ENV`, `LABEL`, `WORKDIR`, `USER`, `COPY`, `ADD`, `EXPOSE`, `VOLUME` and `STOPSIGNAL`, `ADD` (local tar archives unpacked, URLs downloaded with mode 0600), `--target`, `--label`, and `-t` any number of times or not at all (an untagged image; the build prints its ID). Unused build arguments get Docker's warning.

The builder also takes the rest of the Dockerfile reference: the `${NAME#pattern}`, `${NAME##pattern}`, `${NAME%pattern}`, `${NAME%%pattern}`, `${NAME/pattern/text}` and `${NAME//pattern/text}` forms; `COPY` and `ADD` with `--chown` (names resolved in the image's passwd and group files), `--chmod` (octal) and `--link`, with owners and modes kept in the built layer; `ONBUILD`, whose triggers run in the image built `FROM` it and are not passed on; and `RUN --mount` with `bind` (context, stage or image, read-only unless `rw`), `cache` (kept between builds, `id`, `sharing`, `mode`), `tmpfs`, `secret` (`bocker build --secret id=ID,src=PATH` or `env=VAR`; a file under `/run/secrets` or an environment variable) and `ssh` (`bocker build --ssh default`, setting `SSH_AUTH_SOCK`), plus `RUN --network` and `--security=sandbox`. Nothing mounted reaches the image. `bocker builder prune` (`-a`, `-f`, `--filter until=`/`id=`) removes cache-mount caches no build is using, and the Engine API lists them in `/system/df` and prunes them with `/build/prune`, so `docker system df` and `docker system prune` include them.

Images move through the service by archive and registry, as with `dockerd`: `GET /images/get` and `/images/{name}/get` stream a `docker save` archive, `POST /images/load` loads one, `POST /auth` checks a login against a registry (saving nothing, as Docker does), `POST /images/{name}/push` pushes with Docker's per-layer progress (every local tag of the repository when no tag is given), `POST /build` builds a tar context with Bocker's builder (with `buildargs`, `labels`, `target`, any number of `t`, and `q`) and streams `Step N/M` lines, and `POST /commit` makes an image from a container. Large bodies stream instead of being held in memory. So `docker save`, `load`, `login`, `push`, `commit` and `DOCKER_BUILDKIT=0 docker build -t NAME .` work, and Docker Compose v2 runs `up -d`, `ps`, `logs` and `down` on a project, on its default network or none.

## Events and `bocker events`

Every change to a container or an image is recorded in an event log in the store, whichever program made it: the CLI, the Engine API service or a container's monitor. Containers report create, start, die (with the exit code), kill (with the signal number), stop, restart, pause, unpause, rename (with the old name), update and destroy; images report tag, untag, delete, import, load and pull. `bocker events` (also `bocker system events`) shows them as `docker events` does: `--since` replays history (a Unix timestamp, an RFC 3339 time, a date, or a duration such as `10m`), `--until` ends the stream, and without it new events follow. `--filter` takes Docker's keys (`type`, `event`, `container`, `image`, `label`), and `--format` takes `json` or a Go template with Docker's field names. `docker events` through `bocker system service` reads the same log, with Docker's rule that `since` or `until` replays history. The log keeps two files of about 1 MiB and survives restarts. Times print in UTC.

## Optional BuildKit npm packages

`@sugatoray-ai/bocker-buildkit` (Linux only, installed on request with `npm install --global @sugatoray-ai/bocker-buildkit`) pins `@sugatoray-ai/bocker-buildkit-linux-x64` and `-linux-arm64`, which carry the unmodified `buildkitd` (BuildKit v0.35.2) and `rootlesskit` (v2.3.6) with their licences. The versions and SHA-256 digests live in `scripts/buildkit.pins`; `scripts/fetch-buildkit.sh` checks downloads against them and `scripts/stage-buildkit-package.cjs` writes the packages. The main `@sugatoray-ai/bocker` package doesn't depend on them. `bocker buildkit info` shows which `buildkitd` and `rootlesskit` Bocker found, their source and versions, and notes a version other than the pinned one. Each binary comes from `BOCKER_BUILDKITD`/`BOCKER_ROOTLESSKIT`, then the package the npm launcher found (`BOCKER_BUILDKIT_PACKAGE`, checked for this platform and Bocker's exact version), then a checkout's `native/buildkit-linux-<arch>/` beside `native/linux-<arch>/`, then `PATH`; with none, the error gives `npm install --global @sugatoray-ai/bocker-buildkit`. `bocker buildkit start` runs `buildkitd --rootless` under RootlessKit in the background (one per store, youki as the OCI worker, socket `$XDG_RUNTIME_DIR/bocker/buildkitd.sock` or in the store, root, log and PID record in the store's `buildkit/`); `info` shows whether it is running, and `stop` stops it. `start` registers it with `docker buildx` as the remote builder `bocker` (`default-load=true`, no `--use`; replaced when its endpoint differs) ahead of the Docker context `bocker` (which `docker build` in that context then uses; an existing context is set aside and put back, re-selected if it was current), so `docker build` works with BuildKit through the Engine API (`--builder bocker`, `BUILDX_BUILDER=bocker`, or that context). `bocker system service` also starts on demand: it serves on a socket passed by systemd socket activation and exits after `--idle-timeout` with no open connection. BuildKit starts on demand too: `bocker buildkit serve [--idle-timeout D]` listens on BuildKit's socket (or one systemd passes), starts `buildkitd` on a socket in the store at the first connection and relays to it, and stops it when idle or on SIGTERM; `bocker system service --install` writes and enables `bocker-buildkit.socket`/`.service` for it and registers the builder when BuildKit is installed (`src/buildkit_serve.rs`). Through the Bocker VM, the guest serves BuildKit on vsock port 2376 (`buildkit serve -H vsock://:2376`, kept running by init), and the host's `buildkit serve --forward vsock://CID:2376` (the default with `BOCKER_HOST=vsock://CID:PORT`) listens on BuildKit's socket, registers the builder and relays builds there, so `docker build` builds in the VM into the VM's store. On its default socket it creates or updates the Docker context `bocker` for its socket without switching to it (`docker context use bocker` is the user's choice). Code: `src/buildkit.rs`. Tests: `tests/packages/bocker/buildkit_packages.cjs`, `buildkit.rs`, and the launcher tests in `platform_packages.cjs`.
