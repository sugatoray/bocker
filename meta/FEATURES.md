# Bocker features

This inventory describes the implementation on `codex/add_bocker`, including additions after the initial Bocker 0.3.0 package. See the [package README](../src/packages/bocker/README.md) for examples and the [Docker CLI comparison](../docs/docker-cli-parity.md) for compatibility gaps.

## Runtime and distribution

- Rootless Linux container execution through the bundled Rust OCI runtime. The current npm package targets Linux x86-64, requires Node.js 22 or newer, and installs the `bocker` command as `@sugatoray-ai/bocker`. Installation from the packed tarball needs no separate engine, daemon, compiler, or runtime download.
- An on-disk image and container store. Set `BOCKER_HOME` to use another directory. Bocker also recognizes the earlier `CRATEPORT_HOME` setting and can reuse the previous default store.

## Images and registries

- `pull` and `image pull` retrieve public and private Docker Registry V2 and OCI images, select the host Linux platform from a manifest list or the one named by `--platform OS/ARCH[/VARIANT]`, and verify SHA-256 digests. `create` and `run --platform` pull the requested platform when the local image is for another one.
- `search` finds repositories through Docker Hub or a registry's v1 search API, with `--limit`, `--filter stars=N` and `--filter is-official=BOOL`, `--no-trunc` and Go-template `--format`. For registries without v1 search, including Bocker Registry, it lists matching names from the repository catalog.
- `login --password-stdin` and `logout` manage credentials in Bocker's private store. Without a saved login, authentication challenges use Docker's `credHelpers`, `credsStore` or plaintext `auths` from `$DOCKER_CONFIG` or `~/.docker`. Identity tokens are unsupported. Push and pull support Basic and Bearer challenges, with HTTPS by default and optional plain HTTP for loopback registries.
- `manifest create`, `annotate`, `inspect`, `push` and `rm` assemble multi-platform manifest lists from images already in a registry, adjust entry platforms, and publish them as an OCI index or Docker manifest list.
- `push` and `image push` publish a tagged, single-platform OCI image with its existing image ID. They reuse blobs present in the target repository and publish the manifest after the blobs are available.
- `registry user add --password-stdin` creates a local registry account with an Argon2id password hash. `registry serve` starts a persistent loopback registry and bundled browser dashboard. The port defaults to `5000` and can be set with `BOCKER_REGISTRY_PORT` or `--port`.
- The registry dashboard supports authenticated repository search, tag selection and deletion, platform and image metadata, and copying pull commands. OCI clients can delete a tag through the Distribution API.
- `registry serve --listen --tls-cert --tls-key` serves the registry and dashboard over HTTPS. Non-loopback listeners require TLS.
- `registry user grant` and `registry user revoke` set per-repository `read`, `write`, and `admin` access for the dashboard and OCI Distribution API. HTTPS requires explicit grants.
- `registry gc --dry-run` reports reclaimable files and bytes. `registry gc` removes unreferenced content while preserving dependencies of remaining tags and unfinished uploads. Both require a stopped registry.
- `load` reads Docker and OCI image-layout archives from a file or stdin. It can select a platform from an OCI index and verifies blob sizes, digests, and uncompressed layer digests before updating image tags. Image layers support plain tar, gzip, and Zstandard, including layer whiteouts.
- `save` and `image save` export one or more local image references to a Docker archive on stdout or through `-o`. Images with preserved configuration bytes retain their image ID on export and reimport. Older stores may produce a different ID when the configuration is serialized again.
- `save --format oci` exports a native OCI image layout and preserves the image ID. It uses the original config bytes, stored layer blobs, and any explicitly selected tags.
- `import` and `image import` turn a root filesystem tar, gzip archive, or Zstandard archive into a single-layer Linux image. They accept files, stdin, and HTTP(S) URLs, with an optional tag, platform, history message, and repeated Dockerfile config changes. Invalid downloads, archives, or config changes leave existing tags intact.
- `history` and `image history` display OCI history newest first. They support platform selection, table and newline-delimited JSON output, Go templates with Docker formatting helpers, quiet IDs, full IDs and commands, and raw dates and sizes. Missing metadata is left blank.
- `images` and `image ls` list local image IDs and tags. `image inspect` displays stored image metadata as JSON. `tag` and `image tag` add a reference. `rmi` and `image rm` remove one or more references and reclaim unused image data while keeping layers shared with remaining images.
- `images` and `image ls` accept a repository and optional tag, plus reference, label, dangling, before, and since filters. They support explicit table, newline-delimited JSON, and Go templates, with quiet IDs, full IDs, and a digest column.
- `image prune` removes dangling images or, with `--all`, all unused images. It supports age and label filters, asks for confirmation unless `--force` is given, and preserves images referenced by containers and layers used by remaining images.
- Image commands resolve Docker Hub aliases, omitted `:latest` tags, full image IDs, and unique short IDs. Existing tags remain addressable. An ambiguous prefix returns an error.
- `run` and `create` support `--pull=missing|always|never`. Missing named images are pulled by default. Full image IDs, explicit `sha256:` prefixes, and prefixes that resolve to local IDs use the local store.

## Containers and workspaces

- Container commands accept names, full 64-character IDs and unique prefixes. `inspect` returns the full ID in `container.id`. `ps` shows its first 12 characters. Ambiguous prefixes are rejected.
- `rename` and `container rename` change a container name without restarting it. Its ID, files, logs and runtime state persist. The old name is available immediately.
- `top` and `container top` show host process IDs and command lines for running or paused containers. They support `-eo pid,ppid,comm` and selected `ps` columns.
- `start`, `stop` and `rm` accept multiple names or IDs and support the `container` aliases. Successful references print in input order. Failed targets produce a nonzero result after the remaining targets run. Attached start requires a single target. Stop accepts `--signal` and `--timeout`. Use `rm --force` to kill workloads before removing them.

- `create` prepares a container for later startup. `run` starts a new container in the foreground or detached. Foreground runs support stdin, TTY allocation, exit-code propagation, and automatic cleanup with `--rm`.
- `create` and `run` apply `--env-file` files in order, then apply explicit `-e` overrides. Bare keys read the host environment. When the host key is absent, a bare key in a file is skipped and `-e NAME` removes that variable.
- `create` and `run` merge image labels with repeated `--label-file` settings and explicit `-l` or `--label` values, in that order. Inspect and commit retain the result.
- `start` starts existing containers, with optional foreground attachment. `stop` allows a configurable grace period before sending SIGKILL. `rm` removes stopped or never-started containers.
- `restart` starts or restarts existing containers in place. It accepts multiple names, a configurable stop signal, and a timeout with `-1` for an indefinite wait.
- `create` and `run` accept `--restart no|on-failure[:MAX]|always|unless-stopped`. The detached monitor restarts the workload after it exits, waiting 100 ms and doubling the delay after each quick exit up to one minute. `on-failure` restarts only after a nonzero exit, up to `MAX` times when given. A `stop`, `kill` with SIGKILL or the stop signal, or `rm -f` leaves the container stopped, and a manual `start` or `restart` resets the count. `inspect` reports `restart_count`. `run --rm` cannot be combined with a restart policy.
- `create` and `run` accept `--health-cmd`, `--health-interval`, `--health-timeout`, `--health-retries`, `--health-start-period` and `--no-healthcheck`, overriding the image `HEALTHCHECK` one setting at a time. The detached monitor runs each check inside the container. `ps` shows `(health: starting)`, `(healthy)` or `(unhealthy)`, and `inspect` reports the status, failing streak and the last five results with up to 4 KiB of output each. Failures during the start period do not count, and a check that outlives its timeout records exit code -1.
- `create` and `run` accept resource limits: `-m`/`--memory`, `--memory-reservation`, `--memory-swap` (`-1` for unlimited swap), `--cpus`, `-c`/`--cpu-shares`, `--cpu-period`, `--cpu-quota`, `--cpuset-cpus`, `--cpuset-mems`, `--pids-limit`, repeated `--ulimit TYPE=SOFT[:HARD]` and `--shm-size`. Sizes use Docker's binary units (`64m`, `1g`), and Docker's checks apply, such as the 6 MB memory minimum. A rootless user needs delegated cgroup v2 controllers for the runtime to apply cgroup limits. `update` and `container update` change the limits and `--restart` policy of existing containers, applying limits to running containers through the runtime.
- `create` and `run` accept `--read-only`, `--cap-add` and `--cap-drop` (with or without `CAP_`, or `ALL`), `--privileged`, and `--security-opt no-new-privileges[=true|false]` or `seccomp=unconfined`. Bocker starts from no capabilities and no-new-privileges, which is stricter than Docker's defaults. `--privileged` grants every capability and lifts the seccomp filter and path masks, all within the rootless user namespace.
- `create` and `run` inherit the image stop signal. `--stop-signal` and `--stop-timeout` set per-container defaults. `stop` and `restart` accept one-time overrides. Commit preserves the effective signal.
- `stats` and `container stats` stream CPU, memory, network, block I/O and thread counts. Use `--no-stream` for one sample, `-a` to include inactive containers, `--no-trunc` for full IDs and `--format` for JSON or templates.
- `attach` and `container attach` follow new output from a detached execution, writing the workload's stdout and stderr to the client's matching streams. TTY workloads use one stream, as in Docker. On a TTY, the workload terminal takes the client window size on connect and after each resize. `run -di` keeps stdin open between clients. Use `--no-stdin` for output only. The client forwards the signals it receives to the workload, except CHLD, PIPE, URG, WINCH and fault signals; use `--sig-proxy=false` to disable forwarding.
- Use `bocker run -dit --name shell alpine sh` or `bocker create -it --name shell alpine sh` followed by `bocker start shell`. Connect with `bocker attach shell`. Each detached start or restart recreates interactive input when the container was created with `-i`.
- On an interactive TTY, press Ctrl+P then Ctrl+Q to leave the container running. This works in `attach`, `run -it` and `start -ai`. Use `--detach-keys ctrl-a,ctrl-b` on any of them for a different sequence. `attach` prints `read escape sequence` and exits with status 1 on detach; `run` and `start` exit with status 0. After `run --rm -it` detaches, the container is removed when its workload exits. Use `wait` to read the workload exit status. Non-TTY input passes through unchanged.
- The npm launcher preserves attachment signals, including on Node releases without execve, where it relays the same signal set to the native client. `run` also accepts `--sig-proxy`.
- `container ls` (also `container list` and `container ps`), `container kill` and `container wait` share their top-level implementations. Batch wait prints exit codes in argument order, skips failed references and returns a failure status if any failed.
- `kill` sends SIGKILL or a custom signal to one or more running containers. It reports errors for unavailable targets and continues with the remaining targets.
- `pause` and `unpause` freeze and resume processes in one or more containers with the runtime cgroup freezer. Paused containers remain visible in `ps` and resume before stopping.
- `container prune` removes stopped and never-started containers, preserves running and paused workloads, and reports full container IDs and writable file bytes. Added or changed regular files count once per inode. Missing base images make the total unknown. It accepts `--force` and repeated `--filter` arguments for `until`, `label` and `label!=`. Age filters skip older records without creation timestamps.
- Detached startup recognizes workloads that finish during the first status check. `wait` prints one saved exit code per named container, for attached and detached starts. It reports unavailable exit codes for stopped runs made before exit status was recorded.
- `cp` and `container cp` copy files and directories between the host and a container's stored root filesystem. They support stdin and stdout tar streams, symlinks, hard links, and ownership preservation within the rootless mapping.
- `export` and `container export` archive the stored root filesystem to stdout or atomically through `--output`. The archive includes writable changes and excludes external mounts.
- `diff` and `container diff` compare the stored root filesystem against the original local image ID. They print `A`, `C`, and `D` for additions, changes, and deletions. Live mounts and directory timestamp-only changes are excluded.
- `commit` and `container commit` append an OCI layer to the original local image, including deletion markers. They retain the effective environment, working directory and command, exclude live mounts, and print the new image ID. A tag, `--author`, `--message`, and repeated `--change` options are optional. By default, running containers require runtime pause support. Use `--pause=false` to allow concurrent writes.
- `ps` lists running containers and `ps -a` includes other states. `inspect` shows the configuration and state as JSON. `exec` runs a command inside a running container, with optional stdin and TTY. `logs` displays output captured from detached containers on the matching stdout or stderr stream. Output from older releases is replayed as stdout. Use `--follow` to stream new output until the container exits.
- Each container has its own writable root filesystem. Container options include a name, environment overrides, an entrypoint override, a working directory, and read-only or read-write directory binds. The caller's host UID and GID map to container root.
- `workspace` mounts the current host directory at `/workspace` by default. It supports a custom mount path, read-only access, TTY control, and retaining the container after exit.

## Networking

- Containers use an isolated network namespace by default. `--network host` selects the host network instead.
- TCP port publishing supports an explicit host IP and port or an automatically assigned host port. Bocker binds to host loopback by default. `port` displays the active mapping, and the relay closes when the container exits.

## Builds

- `build` builds and tags an image from a local Dockerfile and build context. Bocker pulls missing base images and supports named stages, `COPY --from`, basic `.dockerignore` patterns, and shell and JSON forms where applicable.
- Supported instructions are `FROM`, `RUN`, `COPY`, `WORKDIR`, `ENV`, `CMD`, `ENTRYPOINT`, `SHELL`, `USER`, `EXPOSE`, `STOPSIGNAL`, `HEALTHCHECK`, and `LABEL`. Build steps use isolated networking by default and can explicitly use the host network.
- Build output records Dockerfile steps in OCI history and associates the filesystem size with the single stored snapshot.

## Compose

- `compose config`, `build`, `pull`, `up -d`, `ps`, `logs`, and `down` manage projects within the supported Compose subset. Choose a Compose file with `-f` and a project name with `-p`.
- Services support images or local builds, commands, entrypoints, working directories, environment, startup dependencies, directory binds, local named volumes, TCP ports, `restart` policies, `healthcheck` settings, and the `mem_limit`, `cpus`, `pids_limit`, `read_only`, `cap_add`, `cap_drop`, `privileged` and `security_opt` keys. Detached startup can select services, build images, or recreate containers.
- `compose down` preserves named volume data by default. `compose down --volumes` removes that data.
