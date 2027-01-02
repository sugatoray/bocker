# Bocker features

This inventory lists what Bocker can do, including additions after the initial Bocker 0.3.0 package.

- For examples, see the [package README](../src/packages/bocker/README.md).
- For gaps in compatibility, see the [Docker CLI comparison](../docs/docker-cli-parity.md).
- For differences from Docker, see [Docker deviations](DOCKER_DEVIATION.md).

The [feature dashboard](../docs/feature-dashboard.html) reads this file. Give each feature a `###` heading below its area, and put all of its text below that heading. Then [refresh the dashboard](MAINTAINERS.md#records-to-keep-current).

## Runtime and distribution

### Rootless containers from one npm package

Bocker runs rootless Linux containers through the bundled Rust OCI runtime, on Linux x86-64 and arm64.

- `@sugatoray-ai/bocker` installs on any system, and supplies the `bocker` command. It requires Node.js 22 or newer.
- On Linux, npm adds the native binaries for the machine, from `@bocker/linux-x64` or `@bocker/linux-arm64`.
- On other systems, npm adds the client for macOS (`-darwin-arm64`, `-darwin-x64`, with vfkit) or Windows (`-win32-x64`, `-win32-arm64`).
- Installation needs no separate engine, daemon, compiler, or runtime download. On macOS and Windows, the first container command gets the VM image.
- If a platform package is missing (for example after `--omit=optional`), a message names it.

### npm release

Version 0.39.0 is on npm, for the main package and its 13 companion packages.

| Packages | Names |
| --- | --- |
| Main | `@sugatoray-ai/bocker` |
| Native binaries | `@bocker/linux-*`, `@bocker/darwin-*` and `@bocker/win32-*`, for x64 and arm64 |
| VM images | `@bocker/vm-darwin-*` and `@bocker/vm-win32-*`, for x64 and arm64 |
| BuildKit | `@bocker/buildkit`, `@bocker/buildkit-linux-x64` and `@bocker/buildkit-linux-arm64` |

- Each package has a provenance attestation, which links it to the GitHub build.
- A release has the same version for all 14 packages.
- The GitHub release has the VM images, their checksums and their sources.
- From 0.33.1, every package has its own `CHANGELOG.md`.

### Package licences and metadata

- Every npm package has the Apache-2.0 licence and a copy of the repository's `LICENSE`. The VM image packages are the exception. They say `SEE LICENSE IN THIRD_PARTY.md`.
- Packages with binaries have the licence texts of everything compiled into them, in `licenses/`. `THIRD_PARTY.md` links those files and their sources.
- Each package names Sugato Ray as its author. It links the GitHub repository (with the folder of the package), its README and its issue tracker.

### Client for macOS and Windows

On macOS and Windows, `bocker` is a client build without the Linux engine. `docs/design/desktop-platforms.md` has the design.

- These run on the host: `machine`, `ui`, `system service`, `buildkit serve`, help and `--version`. Every other command runs in the Bocker VM.
- The client rewrites host paths with the grammar of the full CLI (`src/cli.json`).
- It passes the terminal, Ctrl+C and resizes of the Windows console.
- The macOS packages bundle vfkit v0.6.4 (pinned by SHA-256).
- `system service` and `buildkit serve` forward Docker tools to the VM:
  - On macOS, through Unix sockets.
  - On Windows, through the named pipes `bocker_engine` and `bocker_buildkit`. `wsl.exe` relays each connection to the guest, which maps Windows paths.

What was tested:

| Package | Status |
| --- | --- |
| macOS | Built in CI. The unit tests run on Apple Silicon, and are only compiled for Intel. The user acceptance test (UAT) of 0.33.0 on a Mac found three bugs, which 0.33.1 fixes. On a Mac with Apple Silicon, 0.35.0, 0.36.0 and 0.37.0 passed the scripted part of the UAT, with following a window resize included. 0.38.0 failed one step in the first run, because the first pull after the VM started found no DNS server yet, and passed everything in the second. 0.39.0 passed all but one step, where the test script still expected the old output of `compose ps`. The steps for Docker parity (29) and for builds and `run` (30) passed with 0.38.0 and 0.39.0 on an Apple M3 Max, and 40 minutes of sleep with 0.39.0. A restart of the Mac, a day of use, `bocker ui`, logins in the keychain, `registry https`, Compose in 0.39.0, all of 0.40.0, and an upgrade of an existing VM remain untested. |
| Windows x64 | Built and unit-tested in CI. Windows Server 2022 imported the WSL2 distribution and ran containers. The maintainer test-ran it on a Devin cloud machine, and it ran fine. A user acceptance test (UAT) remains. |
| Windows on Arm | Cross-built and packed in CI. It has run on no Arm Windows machine yet. |

### Automatic use of the Bocker VM

On macOS and Windows, ordinary `bocker` commands run in the Bocker VM without setup.

- They start the VM when necessary. Concurrent commands share one start. Progress goes to standard error.
- The VM shares the home folder (vfkit) or each drive (WSL).
- On macOS, `system service` and `buildkit serve` forward to the Engine API and BuildKit of the vfkit VM by default, through its guest agent.

### Published ports on macOS

- On macOS, published TCP and UDP ports open on the Mac at the same address and port. This includes everything that the VM listens on, at loopback or every address.
- The ports close when the VM stops listening.
- From 0.33.1, the ports and the commands share one connection to the VM, so many quick connections do not overload vfkit. This needs the VM image of 0.33.1.
- `machine status` lists them.

### Command bridge to a Linux guest

`BOCKER_HOST=unix:///PATH` or `vsock://CID:PORT` makes `bocker` a client of `bocker guest-agent`. The macOS and Windows clients use this bridge.

- The agent runs each command line in a Linux guest. It uses the input, output, terminal, resizes, signals (HUP, INT, QUIT, TERM) and exit status of the client.
- `BOCKER_SHARES=HOST=GUEST;...` maps shared folders. The bridge refuses paths that are not shared. It rewrites:
  - The working directory.
  - Absolute host paths in bind mounts, file options, build contexts, import archives and `cp`.
- The bridge forwards the environment of the client, except variables that describe the client machine.

### VM management on macOS

These commands manage the Bocker VM through vfkit:

- `machine start [--cpus N] [--memory MiB] [--disk-size GiB]`. The start waits until the agent answers.
  - It refuses a data folder whose path vfkit can't use for its sockets, such as one with an accented letter, a space or a comma. The error says to set `BOCKER_HOME`.
- `stop`: a graceful stop, and then a forced stop. It says so when it waits for another command that starts or stops the VM, or downloads its image.
- `status`.
- `rm [--force]`.

The VM has a sparse data disk, and the home folder over virtiofs. The vsock ports of the agent, Engine API and BuildKit are Unix sockets on the host.

### VM management on Windows

The same `machine` commands manage the Bocker VM through WSL2.

- A `bocker` distribution is imported once, with cgroup v2 set up for rootless containers.
- Commands go through `BOCKER_HOST=wsl://bocker`. This is the bridge protocol over `wsl.exe` and `bocker guest-agent --stdio`.
- Resources come from `.wslconfig`.

### VM image download

`machine fetch` downloads and checks the VM image, for macOS (vfkit) and Windows (WSL2).

- It checks the pinned SHA-256 of `manifest.json`. Then it checks the size and SHA-256 of each file against the manifest.
- It reuses verified files. `machine fetch --force` refreshes all boot assets from the selected source after checking their integrity.

### VM image from npm

`BOCKER_VM_IMAGE_SOURCE_TYPE=npm` takes the VM image from an opt-in npm package. Thus the VM starts where `github.com` is blocked.

- The packages are `@bocker/vm-darwin-arm64`, `-darwin-x64`, `-win32-x64` and `-win32-arm64` (96 to 119 MB). All four are available on npm, from 0.30.0.
- Install the package for your platform beside Bocker, at the same version. If it is missing, the error names it.
- `machine fetch` and the first VM start copy the files from it, and check them against the same pins. They contact nothing.
- In 0.33.0, an unset source prefers the installed VM package and downloads if absent. Explicit `default` or `download` selects `BOCKER_VM_IMAGE_URL` or GitHub Releases even with a package installed.

### VM image build

`scripts/build-guest.sh x64|arm64` builds the reproducible VM image that the clients boot.

- **Contents:** Alpine's kernel and pinned packages, with Bocker, youki, `nft`, `uidmap` and rootless BuildKit. BuildKit is `buildkitd`, `buildctl` and RootlessKit from the pinned upstream releases, with youki as its worker.
- **Output:** a kernel, an initramfs and a WSL root filesystem, with `manifest.json` and `SHA256SUMS`.
- **In the guest:**
  - Data is on a virtio disk, and shares use virtiofs.
  - Cgroups are delegated, so limits work.
  - The bridge is on vsock port 1024.

### Optional BuildKit packages

`npm install --global @bocker/buildkit` installs BuildKit from npm, not from GitHub. `buildkit start` and `buildkit serve` run it.

- The packages have the pinned, digest-checked `buildkitd` and `rootlesskit` releases for linux-x64 and linux-arm64.
- `scripts/fetch-buildkit.sh x64|arm64` and `scripts/stage-buildkit-package.cjs` build them.

### Events

`events` (also `system events`) shows the events of the store, as `docker events` does.

| Object | Events |
| --- | --- |
| Container | create, start, die, kill, stop, restart, pause, unpause, rename, update, destroy, exec_create, exec_start and exec_die |
| Image | tag, untag, delete, import, load and pull |
| Network | create, connect, disconnect, destroy and prune |
| Volume | create, mount, unmount, destroy and prune |

- Every CLI command, the Engine API service and the container monitors append to one log in the store. The file is `events.jsonl`, which is rotated at 1 MiB. Thus no event is missed.
- `--since` shows old events again. It takes a Unix timestamp, an RFC 3339 time or a duration such as `10m`.
- Without `--until`, the command follows new events.
- `--filter` takes the keys of Docker: `type`, `event`, `container`, `image`, `network`, `volume` and `label`.
- `--format` takes `json`, or a Go template with the field names of Docker. An attribute that an event does not have prints `<no value>`.
- The default line is the same as Docker's: time, type, action, ID and the sorted attributes.

### Image and container store

Images and containers are in a store on disk.

- Set `BOCKER_HOME` to use another directory.
- Bocker also recognizes the earlier `CRATEPORT_HOME` setting, and can use the previous default store again.

### Versions and engine information

- `version` shows the versions of the client and the engine. On macOS and Windows, the client is the program on the host, and the engine is in the Bocker VM.
- `info` and `system info` show the settings of the engine, the number of containers and images, and warnings.
- Both take `--format` with a Go template or `json`.

### Disk usage

`system df` shows the count, size and reclaimable space of images, containers, volumes and build caches.

- `-v` shows each object.
- `--format` takes `json`, a Go template or `table TEMPLATE`.
- A layer that several images share counts once.

### Prune everything

`system prune` removes stopped containers, unused networks, dangling images and unused build cache.

- `-a` includes tagged images that no container uses. `--volumes` includes unused anonymous volumes.
- `--filter` takes `until`, `label` and `label!`. You cannot use `until` with `--volumes`.
- It asks first, unless you pass `-f`. It checks all filters before it removes something.

## Engine API service

### Server and versions

`system service [-H unix:///PATH]...` serves the Docker Engine API on a private Unix socket. The default is `$XDG_RUNTIME_DIR/bocker/docker.sock`.

- It answers `/_ping`, `/version` and `/info` with API version 1.50. Thus `docker version` and `docker info` work with `DOCKER_HOST`.
- It accepts paths with a version prefix from 1.24. For other versions and unknown paths, it gives the errors of Docker.
- Large request bodies stream. Others have a limit of 16 MiB (413).
- Docker Compose v2 runs `up -d`, `ps`, `logs` and `down` through it.
- TLS on TCP is not available yet. It is the open part of slice E6 in `docs/design/engine-api.md`.

### Read the store

These endpoints read the store, with the 404 messages of Docker:

| Endpoints | Docker commands that work |
| --- | --- |
| `/images/json`, `/images/{name}/json` and `/history` | `docker images`, `inspect` and `history` |
| `/containers/json` (with `all`, `limit`, `size` and the filters), `/containers/{id}/json` | `ps`, `ps -s` and `inspect` |
| `/containers/{id}/stats` | `stats` |
| `/networks` and `/networks/{id}` | `network ls`/`inspect` |
| `/volumes` and `/volumes/{name}` | `volume ls`/`inspect` |
| `/system/df` | `system df` |

- **Filters:** lists take the filters of Docker.
  - `name` is a regular expression for containers.
  - `until` works for images (also in `bocker images`).
  - `dangling` works for networks.
- **Container documents** show `Config.Entrypoint` separately from `Config.Cmd`, and show `Config.ExposedPorts`.
- **`SizeRw`** counts only the changes of the container itself.
- **Stats:** one sample each second until the container is removed. A stopped container gives empty samples. With `stream=false`, the answer has two samples, one second apart, or a single one with `one-shot=true`.
- **`RepoDigests`** lists the digests that a registry gave at `pull` or `push`. You can inspect an image by its digest.
- **Build cache:** `/system/df` lists cache mounts and cached steps as `BuildCache`, and `POST /build/prune` removes them. Thus `docker system df` and `docker system prune` include the build cache. `docker builder prune` needs `DOCKER_BUILDKIT=0`.

- **Platforms:** `/images/json?manifests=1` lists the platforms of each image, for `docker images --tree`. `platform` chooses one for `/images/{name}/json`, `/history`, `/get` and `/push`, and for `/images/load`. `platforms` does it for `DELETE /images/{name}`. Thus `--platform` works for `docker push`, `save`, `load`, `history`, `image inspect` and `rmi`.

### Change the store

The service changes the store as the CLI does, with the 304, 403, 404 and 409 answers of Docker.

| Object | Actions |
| --- | --- |
| Container | create, start, stop, restart, kill, pause, unpause, wait, rename, update, delete and prune |
| Image | tag, delete and prune |
| Network | create, connect, disconnect, delete and prune |
| Volume | create, delete and prune |

Thus `docker run -d`, `create`, `start`, `stop`, `rm`, `rename`, `update`, `wait`, `tag`, `rmi`, the prune commands, and the network and volume commands work.

**Create** takes every setting of Docker that `bocker create` has an option for, and checks it in the same way:

- **Names:** `Hostname`, `Domainname`, `Annotations` and the `MacAddress` of the container or of its network.
- **Sharing:** `IpcMode`, `PidMode`, `UTSMode`, `CgroupnsMode`, `UsernsMode` and `CgroupParent`.
- **Kernel and devices:** `Sysctls`, `OomScoreAdj` and `Devices`.
- **Storage:** `VolumesFrom`, `VolumeDriver` and `Volumes`, which are those of `-v TARGET`.
- **Output and checks:** `LogConfig`, `AttachStdin`, `AttachStdout`, `AttachStderr` and the `StartInterval` of a health check.

- **Networks:** the one of `NetworkMode`, and all others in `EndpointsConfig`, by name or ID. So `docker compose up` works for a service with several `networks`, and `docker run` with more than one `--network`.

A value that Bocker can't use, such as the log driver `syslog`, gives the error 400 with the reason.

### Streams

These endpoints stream. Thus `docker run` in the foreground, `run -i --rm`, `start -a`, `logs -f`, `exec`, `pull`, `import` and `events` work.

- **Logs:** with `follow`, `tail`, `since`, `until`, `timestamps` and `details`.
- **Attach:** before or after start, with input and `StdinOnce`. Detach keys work on any attached input.
- **Wait:** `wait` with `next-exit` and `removed`, and `AutoRemove`.
- **Terminal resize.**
- **Exec:** through pipes or a terminal, with `Env` and `WorkingDir`, and detached.
- **Pulls:** through `images/create`, with Docker's progress for each layer and the login of the client.
- **Imports:** through `images/create?fromSrc`.
- **Events:** `/events` for containers, images, networks, volumes and `exec`. `since` and `until` show the history from the event log of the store, as in Docker.

### Move and build images

| Endpoint | Docker command | Notes |
| --- | --- | --- |
| `images/get` | `docker save` | |
| `images/load` | `docker load` | |
| `/auth` | `docker login` | Checked against the registry and not saved, as in Docker |
| `images/{name}/push` | `docker push` | With Docker's progress for each layer, and `--all-tags` |
| `/build` | `DOCKER_BUILDKIT=0 docker build` | The classic builder, with `Step N/M` lines, `--build-arg`, `--label`, `--target`, `-q` and untagged builds |
| `/commit` | `docker commit` | |

### Docker context

On the default socket, the service creates the Docker context `bocker` on a background thread.

- It runs `docker context create bocker --description Bocker --docker host=unix://SOCKET`. If the context points to another address, it runs `context update`.
- It prints `select it with: docker context use bocker`. It also tells you when the BuildKit builder `bocker` serves `docker build` there.
- It never switches the current context.
- If `docker` is missing or fails, it only prints a note.
- With `-H`, it does not change any context.

### Socket activation and idle exit

- **Socket activation:** systemd can give the service its socket. This applies when `LISTEN_PID` is its own PID and `LISTEN_FDS` is at least 1. The service then:
  - Serves on descriptor 3, and does not bind a socket.
  - Clears those variables, and marks the descriptor close-on-exec, so that children do not inherit it.
  - Says `(socket activation)`.
  - Leaves the socket in place when it exits.
- **Idle exit:** `--idle-timeout DURATION` takes the duration syntax of Docker, and must be more than zero.
  - When no connection was open for that time, the service exits with status 0 and prints `no connections for 10m, exiting`.
  - It removes a socket that it bound itself.
  - Open connections, streams included, keep it running.

### Start on demand with systemd

`system service --install [--idle-timeout DURATION]` writes systemd user units and enables them. It refuses `-H`.

1. It writes the units into `$XDG_CONFIG_HOME/systemd/user` (else `~/.config/systemd/user`).
2. It runs `systemctl --user daemon-reload`.
3. It runs `systemctl --user enable --now bocker.socket`.

| Unit | Contents |
| --- | --- |
| `bocker.socket` | `ListenStream=%t/bocker/docker.sock`, `SocketMode=0600`, `DirectoryMode=0700`, wanted by `sockets.target` |
| `bocker.service` | `ExecStart=<this bocker> system service --idle-timeout 10m` |
| `bocker-buildkit.socket` | `ListenStream=%t/bocker/buildkitd.sock` |
| `bocker-buildkit.service` | `ExecStart=<this bocker> buildkit serve --idle-timeout 10m` |

- **Environment:** the services have `Environment=` lines for `BOCKER_HOME`, `BOCKER_BUILDKIT_PACKAGE_PATH`, `BOCKER_BUILDKITD_PATH` and `BOCKER_ROOTLESSKIT_PATH`, when these are set.
- **BuildKit units:** `--install` writes these only when it finds BuildKit, in the same way as `buildkit info`.
  - It enables both sockets in one `systemctl --user enable --now`.
  - It prints `Enabled bocker-buildkit.socket: docker build starts BuildKit on demand at unix://…`.
  - It registers the buildx builder `bocker` at that socket.
  - Without BuildKit, it prints how to install it and run `--install` again.
- **Failure:** if `systemctl --user` fails, the command exits 125 and keeps the units. It prints the commands to run when systemd runs for the user.
- **`--uninstall`** runs `systemctl --user disable --now` on the units that exist, removes them and reloads. If nothing is installed, it says so.

### Several sockets and vsock

- `system service -H vsock://:PORT` serves the Engine API on vsock. This works on Linux, as in the Bocker VM. It prints `bocker: serving the Docker Engine API on vsock port N`.
- You can repeat `-H`. For example, `system service -H vsock://:2375 -H unix:///run/bocker/docker.sock` serves both. It prints one `serving the Docker Engine API on …` line for each.
- With any `-H`, the service creates no Docker context.
- The init of the guest runs the service in this way, on port 2375 (`guest/engine`, in its own cgroup leaf). The `bocker` user owns `/run/bocker`, with mode 0700.

### Forward to another Engine API

`system service --forward ADDRESS` relays each connection, byte for byte, to another Engine API. Docker tools on the host thus use the engine in the VM.

- `ADDRESS` is `unix:///PATH` or `vsock://CID:PORT`. Other values exit 125.
- The service listens on its usual socket, on `-H`, or on a socket from systemd.
- Before it listens, it sends `GET /version` to the address.
  - If there is an answer, it prints `forwarded to ADDRESS (Bocker V, API A)`.
  - If not, it exits 125 with `the Engine API at ADDRESS doesn't answer: …`.
- With `BOCKER_HOST` set, `system service` does not go through the command bridge.
  - `BOCKER_HOST=vsock://CID:PORT` makes it forward to `vsock://CID:2375`.
  - A Unix-socket `BOCKER_HOST` needs `--forward`.
- You cannot use `--forward` with `--install`/`--uninstall`.

### Path mapping when forwarding

With `BOCKER_SHARES` (`HOST=GUEST;...`), the forwarder maps paths between the host and the guest. It reads the variable as the command bridge does. A malformed entry exits 125 before the guest gets a request.

**Requests:** the forwarder changes `POST /containers/create`, with any version prefix, and with a Content-Length or chunked body.

- It rewrites these through the shares, with the longest share first. Windows drive paths are included.
  - The absolute sources in `HostConfig.Binds`.
  - The `Source` of `HostConfig.Mounts` entries of type `bind`.
- It sends the request with a new `Content-Length`. Named volumes do not change.
- For a path outside every share, it answers 400 with `Mounts denied: PATH is not in a folder shared with the Bocker VM (SHARES)`. The guest gets nothing.

**Replies:** the forwarder changes a `200` JSON reply to `GET /containers/{id}/json` or `GET /containers/json`, with any version prefix.

- It maps the bind sources in `Mounts` back to host paths, with the longest guest prefix first. It does the same in `HostConfig.Binds`/`HostConfig.Mounts`, where present.
- For example, `/mnt/c/Users/me/src` becomes `C:\Users\me\src` with Windows shares.
- It sends the reply with a new `Content-Length`.
- These do not change: volumes, error replies, and sources outside every share (the Docker socket of the guest, and folders that only the guest has).

**Docker socket mounts:** the forwarder handles these before the shares. A bind in `Binds` or bind `Mounts` points to the Engine API socket of the guest, `/run/bocker/docker.sock`, if its source is one of these:

- `/var/run/docker.sock`.
- A socket that the forwarder serves on.

Thus containers that control Docker reach the engine of the guest, as with Docker Desktop. `BOCKER_VM_DOCKER_SOCKET` names another socket.

Other requests do not change. Without `BOCKER_SHARES`, other paths do not change.

## Images and registries

### Pull

`pull` and `image pull` get public and private images from Docker Registry V2 and OCI registries.

- They select the Linux platform of the host from a manifest list, or the platform that `--platform OS/ARCH[/VARIANT]` names.
- All platforms of an image that you pull are kept under its name. The name stands for the platform of the host if it is there.
- They verify SHA-256 digests.
- `-a`/`--all-tags` pulls every tag that the registry lists for a repository. It stops at the first failure.
- `-q`/`--quiet` prints only the full name of the image.
- `create` and `run --platform` pull the requested platform when the local image is for another one.

### Pull policy

`run` and `create` support `--pull=missing|always|never`.

- By default, Bocker pulls named images that are missing.
- These use the local store: full image IDs, explicit `sha256:` prefixes, and prefixes that resolve to local IDs.

### Search

`search` finds repositories through Docker Hub, or through the v1 search API of a registry.

- Options: `--limit`, `--filter stars=N`, `--filter is-official=BOOL`, `--no-trunc`, and `--format` with `json`, a Go template or `table TEMPLATE`.
- Some registries have no v1 search, Bocker Registry included. For these, it lists matching names from the repository catalog.

### Login

`login --password-stdin` and `logout` manage logins in the credential store of the system: the macOS keychain, the Windows Credential Manager, or the Secret Service of a Linux desktop.

- Without a store, `login` warns and saves the password as readable text in a private file. `BOCKER_CREDENTIAL_STORE=file` chooses this file.
- On macOS and Windows, the password stays on the computer, outside the VM.
- Without a saved login, authentication challenges use the `credHelpers`, `credsStore` or plaintext `auths` of Docker. These come from `$DOCKER_CONFIG` or `~/.docker`.
- Identity tokens are not supported.
- Push and pull support Basic and Bearer challenges. HTTPS is the default. Plain HTTP is optional for loopback registries.

### Push

`push` and `image push` publish a tagged image with its existing image ID. They use blobs that are already in the target repository. They publish the manifest after the blobs are available.

- `-a`/`--all-tags` pushes every local tag of a repository.
- `-q`/`--quiet` prints only the full name of the image.
- An image whose platforms are all in the store goes as a whole, with its original index. Otherwise, only the platform of the host goes, and a note says so.
- `--platform` publishes one platform, and refuses an image that doesn't have it.

### Multi-platform manifest lists

`manifest create`, `annotate`, `inspect`, `push` and `rm` make manifest lists from images that are already in a registry. They publish the list as an OCI index or a Docker manifest list.

- `annotate` sets the operating system, architecture and variant of an entry, and its `--os-version`. `--os-features` adds features, separated by commas.
- `inspect` shows a local list, the manifest of one of its entries, or what a registry has.
- `inspect -v` shows each image with its name, its platform, its manifest, and the original bytes in base64.

### Load

`load` reads Docker and OCI image-layout archives from a file or stdin.

- It loads all platforms in the archive under one name, or those that `--platform` names, separated by commas.
- Before it updates image tags, it verifies blob sizes, digests, and uncompressed layer digests.
- Layers can be plain tar, gzip or Zstandard, with layer whiteouts.
- `-q` is accepted. It changes nothing, because `load` shows no progress.

### Save

`save` and `image save` export one or more local image references to a Docker archive, on stdout or through `-o`.

- Images with preserved configuration bytes keep their image ID when you export and import them again. Older stores can give a different ID, because the configuration is serialized again.
- An image with several platforms goes as a whole, with its original index. Its archive has both the OCI layout and the `manifest.json` of Docker.
- `--platform` takes one or more platforms, separated by commas, and refuses an image that is for none of them.
- `save --format oci` exports a native OCI image layout, and preserves the image ID. It uses the original config bytes, the stored layer blobs, and the tags that you select.

### Import

`import` and `image import` make a single-layer Linux image from a root filesystem.

- The source is a tar, gzip or Zstandard archive, from a file, stdin, or an HTTP(S) URL.
- You can give a tag, a platform, a history message, and repeated Dockerfile config changes.
- An invalid download, archive or config change does not change existing tags.

### Image history

`history` and `image history` show the OCI history, newest first.

- They can select a platform.
- Output: a table, newline-delimited JSON, or Go templates with the formatting helpers of Docker.
- They can show quiet IDs, full IDs and commands, and raw dates and sizes.
- Missing metadata is blank.

### List, tag and remove images

- `images` and `image ls` list local image IDs and tags.
  - They accept a repository and optional tag, and the reference, label, dangling, before, and since filters.
  - The table has the columns of Docker 29: IMAGE, ID, DISK USAGE, CONTENT SIZE and EXTRA. `U` marks an image that a container uses. In a terminal, the table fits the width and has colors, unless `NO_COLOR` is set.
  - `--tree` shows the platforms of each image, also those that are not in the store, with their sizes. Sizes of an image count all its platforms.
  - `--no-trunc`, `--digests` and `--format table` print the table with REPOSITORY, TAG and CREATED.
  - Other output: newline-delimited JSON or Go templates, with quiet IDs and full IDs.
  - Untagged images show only with `-a`/`--all` or the dangling filter.
  - `--digests` shows the digest that a registry gave at `pull` or `push`.
- `image inspect` shows one or more images as a JSON array in the layout of Docker, with `RepoDigests`. It takes `--format`, and `--platform`, which chooses one platform, and refuses an image that doesn't have it.
- `tag` and `image tag` add a reference.
- `rmi` and `image rm` remove one or more references. They delete image data that is not used, and keep layers that other images share.
  - They refuse an image that a container uses. `--force` removes it if the container is stopped, but never if it runs.
  - If the image has another tag, they remove only the tag that you name. The last tag takes all platforms of the image with it.
  - An image ID with more than one tag needs `--force`.
  - `--platform linux/arm64,linux/amd64` removes only these platforms. It needs `--force`, because every name of the image loses them. The names then stand for the platforms that are left. They go with the last platform.
  - If one removal fails, the others continue, and the exit status is 1.

### Prune images

`image prune` removes dangling images. With `--all`, it removes all unused images.

- It supports age and label filters.
- It asks for confirmation unless you give `--force`.
- It keeps images that containers use, and layers that other images use.

### Image names

Image commands accept Docker Hub aliases, names without `:latest`, full image IDs, and unique short IDs. You can still use existing tags. An ambiguous prefix gives an error.

### Browser interface

`bocker ui` serves a page on `127.0.0.1` and opens it in the browser. The proposal is in [`notes/bocker-ui/`](notes/bocker-ui/PROPOSAL.md).

- **Dashboard:** the opening view. It shows the state of the VM with a button to start or stop it, counts, and the running containers. Closing the page leaves the VM running.
- **Containers:** list, filter, run, start, stop, delete, live log and details. The list and the page of a container show its CPU and memory, as `bocker stats` measures them, every 3 seconds while you look at them.
- **Images:** list, pull with progress, run and delete. **Volumes and networks:** list, create and delete. A new network can have a subnet and a gateway, and can be closed to the internet.
- **Explore:** search Docker Hub, read about an image, choose a tag and pull it.
- **My registry:** the repositories, tags and image details of the local registry, with the registry's own sign-in. Its card shows the registry's address, sets a new password for an account that exists (**Forgot it?**), has an eye in each password field that shows or hides it, and opens the steps to add an account beside the form. A setting puts that help under the button (the default), in the corner of the card or at the top of the page. Delete a tag, or copy a pull command. It finds the registry on `BOCKER_REGISTRY_PORT`, over HTTP or with [`--https`](#local-https). A registry with a certificate of your own doesn't show.
- **Engine:** on macOS and Windows, the state, resources and forwarded ports of the Bocker VM, with start and stop. The page never starts the VM by itself.
- **Terminal in a container:** the **Terminal** tab on the page of a container runs `bash` in it, or `sh` if it has no `bash`, as the container's user. It reaches only what the container reaches, so it doesn't ask first. A page can have three shells open at a time, the VM shell included. Each one stays open while you look at other sections, and ends when you close the page.
- **VM shell:** on macOS and Windows, a shell inside the VM as its user `bocker`. It asks first, because it reaches the home folder or the Windows drives. Closing the page ends it. It fills the window, with a bar on top, and matches the theme of the page (`Match the app`, the default), at every contrast and brightness. Colors that programs choose get at least 4.5:1, and 7:1 in high contrast. `Always dark` uses the dark colors of that theme on a light page too. Seven more terminal themes, and the user's own from a dialog or `terminal.json` (`BOCKER_UI_TERMINAL_PATH`), with the font and the cursor.
- **CLI reference:** a link in the menu opens the [CLI tour](../src/packages/bocker/docs/cli-tour/README.md) in a new tab, at `/cli-tour`. It has the help of every command with a search box, and recorded terminal sessions. It is compiled into Bocker, works offline and has one dark look of its own.
- **Diagnostics:** the text of `bocker info` with its warnings, after the versions of Bocker, the system and the browser and the state of the VM. **Copy report** copies exactly what the page shows, as a block of code for GitHub. It waits until the report is there. The computer's name and ID, the home folder and the user's name in paths are hidden until the user clears a checkbox. Without a running VM, the report has the rest and the reason. The page never starts the VM by itself. It also says when the VM has an older Bocker than the computer.
- **Version:** beside the name at the top of the page, as a link to Diagnostics.
- **Themes:** Lights Out (the default), Lights Out Green, Lights Out Mint, Evergreen and Panes, in the settings behind the gear. The logo `[_]` and the name keep their shape in all of them, and the page fades when the theme changes. Each has light and dark colors, with a switch at the top of the page, or follows the system. The banners have the same five.
- **High contrast:** a switch in the settings, for every theme. It draws a thin line around every part (a contrast of at least 3:1) and gives text at least 7:1 (WCAG AAA). Until the user chooses, it follows the system.
- **Amount of contrast:** a slider in the settings that works with high contrast off or on, and never moves that switch. With it off, text and lines get stronger, or lines fainter. With it on, its softest step still gives text at least 4.5:1, and buttons and fields 3:1.
- **Brightness of the light page:** a slider in the settings dims light mode, in every theme. Buttons, highlights, the logo and the glow get darker by about as much as the page, toward a deep tone of their own color, so they stay vivid. At every step text has at least 4.5:1 (7:1 in high contrast). Dark mode stays as it is, and doesn't show the slider.
- **Folding menu:** a button folds the list of sections to a strip of icons, or of numbers in Panes, with each name on hover or focus. The browser remembers it. A narrow page always shows the names in a row.
- **Panes:** the list of containers stays beside every section, a frame shows the command that does the same in a terminal, and keyboard shortcuts work on the chosen row.
- The page updates itself from the events of the Engine API.
- Every request needs a key, the app's own address and, for changes, its own origin. The page has a fixed list of actions.
- A container gets no folder unless the user picks one. The whole home folder needs a separate confirmation. The server enforces both.
- The default port is `7070`. Change it with `BOCKER_UI_PORT` or `--port`. `--forward unix:///PATH` shows another Engine API.
- `BOCKER_HOST` can name the Bocker VM of this computer. Any other value exits 125 and says what to do, because the page would list other containers than `bocker ps`.
- `--json` and `--exit-with-stdin` let another program start it and end it. A desktop app is [deferred](notes/bocker-ui/PROPOSAL.md#future-plan---deferred).
- Left for later: browsing files.

### Local registry

`registry serve` starts a persistent loopback registry with a browser dashboard.

- `registry user add --password-stdin` creates a local registry account, with an Argon2id password hash.
- `registry user password --password-stdin` sets a new password for an existing account, also while the registry runs. Its grants stay.
- The default port is `5000`. Change it with `BOCKER_REGISTRY_PORT` or `--port`.
- Over HTTP, it answers an HTTPS attempt at once with an HTTP error. So Docker, which tries HTTPS first, falls back without waiting.
- `registry serve --listen --tls-cert --tls-key` serves the registry and dashboard over HTTPS. Listeners outside loopback require TLS.

### Local HTTPS

`registry https setup` makes a certificate for `localhost`, `127.0.0.1` and `::1`. `registry serve --https` uses it. HTTP stays the default.

- The command asks before it changes the certificates that the computer trusts. `--yes` agrees, and `--no-trust` leaves them as they are.
- It uses the login keychain on macOS, and the root certificates of the user on Windows. On Linux, it uses the certificates of the system, Chrome and Firefox.
- `registry https status` shows what trusts the certificate. `registry https remove` undoes everything.
- Bocker never writes the signing key to disk. The certificate can sign only for these three names.
- The commands of Bocker and `bocker ui` trust the certificate without the system. Accounts work as on HTTP, without grants.
- On macOS and Windows, the commands run outside the VM. The VM gets a copy when the registry starts.

### Registry dashboard

- Signed-in users can search repositories, select and delete tags, see platform and image metadata, and copy pull commands.
- **Themes:** the same five, with the same button and gear as in the browser interface.
- OCI clients can delete a tag through the Distribution API.

### Registry access

`registry user grant` and `registry user revoke` set `read`, `write`, and `admin` access for each repository. The access applies to the dashboard and the OCI Distribution API. HTTPS requires explicit grants.

### Registry garbage collection

- `registry gc --dry-run` reports the files and bytes that it can reclaim.
- `registry gc` removes content without references. It keeps the dependencies of remaining tags and unfinished uploads.
- Stop the registry before you run either command.

## Containers and workspaces

### Command groups

- `container` has all the forms of Docker, such as `container run`, `container exec` and `container logs`. `image` has them too, such as `image build` and `image load`.
- Each form takes the same options as its short form, and does the same.

### Exit statuses

Commands return the exit statuses of Docker, so scripts can use them in the same way.

| Status | When |
| --- | --- |
| 0 | It worked. Also for help, for a group alone such as `bocker container`, and for `rm -f` of a container that does not exist |
| 1 | The command failed, an argument is missing, or the command is unknown |
| 125 | An option is wrong, or Bocker itself failed in `run` or `workspace` |
| 126 | `run` or `exec` can't run the program, because it is a folder or has no permission to run |
| 127 | The program of `run` or `exec`, or the directory of `exec -w`, does not exist |
| 128 + N | Signal N ended the program |
| Others | The status of the program of `run`, `exec`, `start -a`, `compose run` or `compose exec` |

- `compose` returns 1 for its own failures and for wrong options. `compose exec` also returns 126 and 127.
- `start` and `exec -d` return 1 for a program that can't start.
- On macOS and Windows, the client returns the status of the command in the VM. It returns 1 when it can't reach the VM.

### Container names and IDs

- Container commands accept names, full 64-character IDs and unique prefixes. They reject ambiguous prefixes.
- `inspect` returns the full ID in `Id` of each array entry. `ps` shows its first 12 characters.
- `rename` and `container rename` change a name without a restart.
  - The ID, files, logs and runtime state stay the same.
  - The old name is available immediately.

- Files of the image have the owners that the image stores, also in a new volume. Without subordinate IDs, they all belong to root.
### Create and run

- `create` prepares a container that you start later. `run` starts a new container in the foreground or detached.
- Foreground runs support stdin, a TTY, exit codes, and automatic cleanup with `--rm`.
- `--rm` also works with `run -d` and with `create`: the container is removed after its run. It does not go with `--restart`.
- `run -d` and `create` print the full ID. A container without `--name` gets two words as its name, such as `dreamy_saha`.
- `-h`/`--hostname` and `--domainname` set the names inside the container. Without them, the host name is the container's name. On a named network, `/etc/hosts` has the full name and the part before its first dot. `-h` is not the help here: use `--help`.
- Containers have the variables `HOSTNAME` and `HOME`, and `TERM=xterm` with `-t`. `-e` and the image win over them, and `inspect` and `commit` leave them out.
- `/etc/hostname` has the host name, if the image has an `/etc` folder.
- `--cidfile FILE` writes the full ID to a new file. If the file exists, no container is made.
- `--annotation KEY[=VALUE]` gives the runtime extra data. `inspect` shows it in `HostConfig.Annotations`.
- `-q`/`--quiet` hides the line about a pulled image.
- `-a`/`--attach` connects a foreground run only to some of `stdin`, `stdout` and `stderr`. `logs` still has both outputs.
- `run -it` and `exec -it` need a terminal as their input. Otherwise they end with status 1, as in Docker. `-i` or `-t` alone, and `run -dit`, work without one.
- A foreground run passes signals such as Ctrl+C on to the workload, shows its last output, and returns its exit status. After three SIGINT or SIGTERM it gives up, as in Docker, and the container goes on. This is also so with a TTY and for `attach`.
- A container goes on when its client is killed or its terminal closes. Bocker still records its exit status, and with `--rm` removes it at its end.
- With a TTY (`-t`), lines of output and logs end with `\r\n`, as in Docker (from 0.33.1).
- Each container has its own writable root filesystem.
- `/sys` shows the kernel's `sysfs` with the network devices of the container, and its cgroup in `/sys/fs/cgroup`. Both are read-only, and writable with `--privileged` as far as the kernel permits it without root. `/sys/firmware` and `/sys/devices/virtual/powercap` are hidden. With `--network host`, it is the `/sys` of the host.
  - Where the kernel does not let a user mount `sysfs`, such as in some containers, `/sys` stays empty.
- Options include a name, environment overrides, an entrypoint override, a working directory, and read-only or read-write directory binds.
- The host UID and GID of the caller map to container root. Other container users map through subordinate ID ranges.

### Start, stop and remove

- `start`, `stop` and `rm` accept multiple names or IDs, and the `container` aliases.
  - They print successful references in input order.
  - If a target fails, the others still run, and the result is nonzero.
- `start` starts existing containers, and can attach in the foreground. An attached start requires a single target.
- `stop` waits for a grace period that you can set, and then sends SIGKILL. It accepts `--signal` and `--timeout`.
- `rm` removes stopped containers, and containers that never started. Use `rm --force` to kill workloads before it removes them.

### Restart

`restart` starts or restarts existing containers in place. It accepts multiple names, a stop signal, and a timeout. `-1` waits without a limit.

### Restart policies

`create` and `run` accept `--restart no|on-failure[:MAX]|always|unless-stopped`.

- The detached monitor restarts the workload after it exits. It waits 100 ms, and doubles the delay after each quick exit, up to one minute.
- `on-failure` restarts only after a nonzero exit, up to `MAX` times when given.
- These leave the container stopped: `stop`, `rm -f`, and `kill` with SIGKILL or the stop signal.
- A manual `start` or `restart` resets the count. `inspect` reports `RestartCount`.
- You cannot use `run --rm` with a restart policy.

### Health checks

`create` and `run` accept `--health-cmd`, `--health-interval`, `--health-timeout`, `--health-retries`, `--health-start-period`, `--health-start-interval` and `--no-healthcheck`.

- Each option overrides one setting of the image `HEALTHCHECK`.
- The detached monitor runs each check inside the container.
- `ps` adds `(health: starting)`, `(healthy)` or `(unhealthy)` to the status.
- `inspect` reports the status, the failing streak and the last five results, with up to 4 KiB of output each.
- Until the first success in the start period, checks run at the `--health-start-interval`, which is 5 seconds unless you set it.
- Failures during the start period do not count. A check that is longer than its timeout records exit code -1.

### Resource limits

`create` and `run` accept these limits:

| Resource | Options |
| --- | --- |
| Memory | `-m`/`--memory`, `--memory-reservation`, `--memory-swap` (`-1` for unlimited swap) and `--shm-size` |
| CPU | `--cpus`, `-c`/`--cpu-shares`, `--cpu-period`, `--cpu-quota`, `--cpuset-cpus` and `--cpuset-mems` |
| Processes | `--pids-limit`, and repeated `--ulimit TYPE=SOFT[:HARD]` |

- Sizes use the binary units of Docker (`64m`, `1g`). The checks of Docker apply, such as the 6 MB memory minimum.
- A rootless user needs delegated cgroup v2 controllers, so that the runtime can apply cgroup limits.
- Containers and BuildKit `RUN` steps need a cgroup v2 host. On other hosts, a failed start, `buildkit start` and `buildkit info` say so. The `/info` endpoint gives a warning.
- `update` and `container update` change the limits and `--restart` policy of existing containers. The runtime applies the limits to running containers.

### Kernel settings

- `--sysctl NAME=VALUE` sets a kernel setting of the container: `net.*`, `fs.mqueue.*`, and the `kernel.*` settings for shared memory, semaphores and messages. Others belong to the host, and are refused.
- `--umask 027` sets the permissions that new files don't get. `exec` has the same umask.
- `--oom-score-adj N` makes the kernel end the container sooner when memory is short. Only root can lower the score below yours, so Bocker refuses that when the container starts.

### Shared namespaces

| Option | Values |
| --- | --- |
| `--ipc` | `private` (the default), `shareable`, `none`, `host` or `container:NAME`. It includes `/dev/shm` |
| `--pid` | `host` or `container:NAME` |
| `--uts` | `host`. It does not go with `-h` or `--domainname` |
| `--cgroupns` | `private` (the default) or `host` |
| `--userns` | `host`, which changes nothing |
| `--cgroup-parent` | A cgroup that you can write to. Bocker makes it if it isn't there |

- `container:NAME` needs a container that runs. For `--ipc`, it must have `--ipc shareable`. Bocker keeps its ID, so it can get a new name.
- Without root, both containers must be on user-defined networks, or neither of them.
- When a container in a shared PID namespace ends, Bocker ends all its processes, as Docker does.

### Security options

`create` and `run` accept:

- `--read-only`.
- `--cap-add` and `--cap-drop`, with or without `CAP_`, or `ALL`.
- `--privileged`. It grants every capability, and removes the seccomp filter and path masks. All of this stays in the rootless user namespace.
- `--security-opt no-new-privileges[=true|false]` or `seccomp=unconfined`.

By default, containers have seven capabilities: `CHOWN`, `DAC_OVERRIDE`, `FOWNER`, `KILL`, `NET_BIND_SERVICE`, `SETGID` and `SETUID`. They also use no-new-privileges. This is stricter than Docker.

- Images that start as root and switch to another user, such as nginx, Apache and Redis, run without extra flags. This needs subordinate ID ranges on the host.
- All container users can listen on ports below 1024, such as 80. This is not possible with `--network host`, except in the Bocker VM.
- `--cap-drop` removes a capability, and `--cap-drop ALL` removes all of them.
- `RUN` steps of `bocker build` have only `NET_BIND_SERVICE`, and cannot switch users.

### Container users and groups

- `create`, `run` and `exec` accept `-u`/`--user USER[:GROUP]`, by name or numeric ID. `create` and `run` accept repeated `--group-add`.
- Names resolve through the `/etc/passwd` and `/etc/group` of the image. Bocker reads these without following symbolic links.
- A user other than root has only its own groups, and not yours. Root keeps your groups, for access to your files.
- A user without a group gets its supplementary groups. `HOME` follows the passwd entry unless you set it.
- Without `--user`, the image `USER` applies.
- Non-root IDs map through the ranges of the calling user in `/etc/subuid` and `/etc/subgid`. They need `newuidmap` and `newgidmap`.
- `exec --user` must fit the existing mapping of the container.

### Environment files

`create` and `run` apply `--env-file` files in order, and then explicit `-e` overrides. A key without a value reads the host environment. If the host does not have the key:

- A key in a file is skipped.
- `-e NAME` removes that variable.

### Labels

`create` and `run` merge image labels, then repeated `--label-file` settings, and then explicit `-l` or `--label` values. Inspect and commit keep the result.

### Stop signal and timeout

- `create` and `run` use the stop signal of the image.
- `--stop-signal` and `--stop-timeout` set defaults for the container.
- `stop` and `restart` accept overrides for one use.
- Commit keeps the signal that applies.

### Volumes

`volume create`, `volume ls`, `volume inspect`, `volume rm` and `volume prune` manage local volumes. The data is in `volumes/<name>/_data` in the store.

- **`create`** takes a name or generates one.
  - It accepts `--label`, and only the `local` driver.
  - If a volume with the same name exists, it returns that volume and does not change it.
- **`ls`** accepts `-q`, `--filter dangling=|name=|label=|driver=` and `--format table|json|TEMPLATE`.
- **`inspect`** takes several names, and `-f`/`--format` with `json` or a Go template. See [Inspect objects](#inspect-objects).
- **`rm`** refuses volumes that a container uses. `-f` accepts missing ones.
- **`prune`** removes unused anonymous volumes, or every unused volume with `-a`.
  - It asks for confirmation. `-f` skips this.
  - It accepts `label=` and `label!=` filters.

### Host-folder volumes

A volume can keep its data in a host folder: `volume create --opt type=none --opt o=bind --opt device=/PATH`.

**Options:** `-o`/`--opt KEY=VALUE` takes the keys `type`, `o` and `device` of the local driver. `DriverOpts` in `POST /volumes/create` takes the same keys. Bocker accepts only `type=none` with `o=bind` (or `rbind`), and an absolute `device`.

| Mistake | Error |
| --- | --- |
| Another key | `invalid option key: "KEY"` |
| No `=` | `invalid option "X": use KEY=VALUE` |
| Another type | `only host-folder volumes are supported: --opt type=none --opt o=bind --opt device=/PATH` |
| A relative device | `volume device must be an absolute path, not "X"` |
| A device that does not exist when you create a container | `mount volume NAME: device PATH: No such file or directory …` |

**Behavior:**

- `volume.json` keeps the options. `volume inspect` and `/volumes` show them.
- A container that mounts the volume binds the device, not `_data`. The spec source and the mount `Source` of the container are the device. `Mountpoint` stays `_data`.
- An empty device gets the files from the image path that it covers, unless you use `nocopy`.
- When you remove the volume, Bocker removes only its record.

**From a container:** `--mount type=volume` takes `volume-driver=local` and repeated `volume-opt=KEY=VALUE`.

- The same checks apply. Another driver gives `unsupported volume driver`.
- The options apply when the mount creates the volume, named or anonymous. An existing volume keeps its options, as in Docker.
- On bind and tmpfs mounts, they give `unexpected key 'volume-opt' for mount type …`.
- `POST /containers/create` reads the same settings from `HostConfig.Mounts[].VolumeOptions` (`NoCopy`, `DriverConfig.Name`, `DriverConfig.Options`). It refuses an option value with a comma (400).

### Mounts

**`-v`:** `create` and `run` take `-v [SOURCE:]TARGET[:ro|rw|nocopy|z|Z]`.

| Source | Result |
| --- | --- |
| Starts with `.` or contains `/` | A file or directory bind. Bocker creates a missing source directory, as Docker does. |
| Any other source | A named volume, created on first use |
| No source, only a target | An anonymous volume |

**`--mount`** takes `type=bind|volume|tmpfs` with these keys. It never creates a missing bind source.

- `source`/`src`, `target`/`destination`/`dst` and `readonly`.
- `volume-nocopy`.
- `bind-recursive=enabled|disabled`.
- `tmpfs-size` and `tmpfs-mode`.

**`--tmpfs PATH[:OPTIONS]`** mounts a `noexec,nosuid,nodev` tmpfs.

**`--volumes-from CONTAINER[:ro]`** takes the volumes and binds of another container, which does not have to run.

- What is read-only there stays read-only. A tmpfs is not taken.
- A mount of your own at the same place wins, and so does the last of several containers.

**`--volume-driver`** accepts `local`.

**`--device HOST[:CONTAINER][:rwm]`** adds a device of the host, such as `/dev/fuse`. For a folder, such as `/dev/snd`, it adds all devices in it.

**Behavior:**

- An empty volume gets a copy of the image content at its mount point, unless you use `nocopy`.
- Image `VOLUME` paths without an explicit mount get anonymous volumes.
- Binds and volumes are recursive (`rbind`), so mounts below a bind source stay visible. `bind-recursive=disabled` turns this off.
- Bocker rejects mounts under `/proc`, `/dev` and `/sys`, and duplicate mount points.
- `inspect` lists the mounts.
- `rm -v` removes the anonymous volumes of a container that no other container shares. `run --rm` always does this.

### List containers

`ps` and `container ls` list running and paused containers. `container list` and `container ps` do the same.

- The columns are the same as Docker's: CONTAINER ID, IMAGE, COMMAND, CREATED, STATUS, PORTS, NAMES.
- The status is text such as `Up 5 minutes (healthy)`, `Up 2 hours (Paused)`, `Exited (0) 3 minutes ago` or `Created`.
- The newest container is first.
- `-a` includes other states, `-q` prints only IDs, and `--no-trunc` shows full IDs and commands.
- `-n`/`--last` and `-l`/`--latest` show the last created containers, in all states. `-s`/`--size` adds the size of the writable files.
- `--filter KEY=VALUE` has the same keys as the Engine API, such as `name`, `label`, `status`, `ancestor`, `health`, `network` and `volume`. Values of one key are alternatives, and all keys must match. Of several `label` filters, all must match, as in Docker.
- `--format` takes `table`, `json`, a Go template or `table TEMPLATE`.
- Each start records its start time. The exit time is the time when the exit code was recorded.

### Inspect objects

`inspect` takes one or more names, and prints a JSON array in the layout of Docker.

- It looks for a container, then an image, a network and a volume. `--type` limits the search to one of them.
- `container inspect`, `image inspect`, `network inspect` and `volume inspect` look for one type only.
- `-s`/`--size` adds `SizeRw` and `SizeRootFs` to containers.
- `-f`/`--format` prints a Go template or compact JSON, for example `{{.Name}} {{.State.Status}}`.
- For a missing name, it prints the others first, or `[]` if there are none. Then it reports the missing name, with exit status 1.
- The document is the same as in the Engine API.

### Templates

Each `--format` that takes a Go template follows Docker.

- A list prints as `[a b]`, and a map as `map[key:value]` with sorted keys.
- These functions are available: `json`, `join`, `split`, `lower`, `upper`, `title`, `truncate`, `pad`, and those of Go, such as `index`, `len`, `print` and `printf`.
- The commands that list something, `history`, `search`, `stats` and `system df` turn `\t` and `\n` in the template into a tab and a line end. As in Docker, `inspect`, `events`, `info` and `version` do not.
- `table TEMPLATE` adds the headings and aligns the columns.

### Init process

`create` and `run` accept `--init`.

- The init is the binary of Bocker, mounted read-only at `/sbin/docker-init`. It is the first process of the container.
- It forwards signals to your command, cleans up finished child processes, and returns the exit status of your command.
- `BOCKER_INIT_BINARY_PATH` names another init binary.
- `ps`, `inspect` and `commit` show your command without the init.

### Exec

`exec` and `container exec` run a command inside a running container, with optional stdin and TTY.

- `-d` starts the command in the background, and returns once it runs. Nobody sees its output. A command that can't start is an error.
- `-e`/`--env` and `--env-file` set variables, in the order of Docker: the files first, then `-e`. `-e KEY` passes on the caller's variable, or removes the container's when the caller has none.
- `-w`/`--workdir` takes an absolute path.
- `--privileged` gives every capability, and lets programs gain privileges. It is refused in a container on a user-defined network, as a privileged container is.
- With `-it` on a terminal, the [detach keys](#detach-from-a-terminal) leave the command running. It also goes on when the client ends.
- `bocker events` shows the end and the exit status of each command, also of those that run in the background.

### Logs

`logs` shows the output of a container, on the matching stdout or stderr stream. Bocker saves it for detached containers, and from 0.37.0 also for those that run in the foreground.

- `-f`/`--follow` streams new output until the container exits.
- `-n`/`--tail` shows only the last lines. They count on both streams together, as in Docker.
- `--since` and `--until` choose lines by their time. They take a Unix timestamp, an RFC 3339 time or a duration, such as `10m`. A time without a zone is in UTC. `--tail` counts first.
- `-t`/`--timestamps` shows the time of each line, in UTC.
- `run` and `create` limit what is kept with `--log-opt max-size=10m`, and `--log-opt max-file=3` for the number of files. Without them there is no limit. The oldest lines go first. `compress` is accepted, and changes nothing.
- `--log-driver` takes `json-file` (the default), `local`, which keeps at most 5 files of 20 MB, and `none`, which keeps nothing. With `none`, `attach` still works, and `logs` fails.
- `--details` shows a space before each line. Docker has the labels and variables of its log driver there, which Bocker does not have.
- Output from before 0.37.0 has no time. `-t` shows `0001-01-01T00:00:00.000000000Z` for it, and `--since` and `--until` never hide it.

### Processes

`top` and `container top` show the host process IDs and command lines of running or paused containers. They take the usual options of `ps`:

- `-ef` (the default), `-e`, `-l`, `-F`, `-j` and `-y`, and the BSD forms `aux`, `ax`, `j` and `l`. They can be combined, such as `-elf` and `auxww`.
- `-o pid,ppid,comm` and `--format` choose the columns. `pid=ID` changes a title, and `user:20` a width.
- `--sort=-rss` sorts by any column. `f` and `--forest` show a tree.

Options that choose processes, such as `-C` and `-u`, give an error, because `top` shows all processes of the container.

### Resource usage

`stats` and `container stats` stream CPU, memory, network, block I/O and thread counts.

- `--no-stream` gives one sample.
- `-a` includes inactive containers.
- `--no-trunc` shows full IDs.
- `--format` gives JSON or templates.

### Attach

`attach` and `container attach` follow the new output of a detached execution.

- Stdout and stderr of the workload go to the matching streams of the client. TTY workloads use one stream, as in Docker.
- On a TTY, the workload terminal gets the window size of the client, on connect and after each resize.
- `run -di` keeps stdin open between clients. Use `--no-stdin` for output only.
- The client forwards the signals that it receives, except CHLD, PIPE, URG, WINCH and fault signals. `--sig-proxy=false` turns this off. `run` also accepts `--sig-proxy`.
- The npm launcher keeps these signals. On Node releases without execve, it relays the same set of signals to the native client.

### Interactive shells

To start a shell in the background and connect to it:

1. Run `bocker run -dit --name shell alpine sh`. Alternatively, run `bocker create -it --name shell alpine sh`, and then `bocker start shell`.
2. Run `bocker attach shell`.

If you created the container with `-i`, each detached start or restart makes interactive input again.

### Detach from a terminal

On an interactive TTY, press Ctrl+P and then Ctrl+Q. The container continues to run. This works in `attach`, `run -it`, `start -ai` and `exec -it`.

- Use `--detach-keys ctrl-a,ctrl-b` on any of them for a different sequence.
- `attach` returns the exit status of the container when that ends.
- On detach, `attach` and `exec` print `read escape sequence` and exit with status 1. `run` and `start` exit with status 0.
- After `run --rm -it` detaches, Bocker removes the container when its workload exits.
- Use `wait` to read the exit status of the workload.
- Input without a TTY does not change.

### Kill

`kill` and `container kill` send SIGKILL or another signal to one or more running containers. They report an error for a target that is not available, and continue with the others.

### Wait

`wait` and `container wait` print one saved exit code for each named container, for attached and detached starts.

- They print the codes in argument order, and skip references that fail. If one failed, the status is a failure.
- They also work for a workload that finishes during the first status check of a detached start.
- Stopped runs from before Bocker recorded the exit status have no exit code. `wait` reports this.

### Pause

`pause` and `unpause` freeze and resume the processes of one or more containers, with the cgroup freezer of the runtime. Paused containers stay in `ps`. They resume before they stop.

### Prune containers

`container prune` removes stopped containers, and containers that never started. It keeps running and paused workloads.

- It reports full container IDs and the bytes of writable files.
  - Added or changed regular files count once for each inode.
  - If a base image is missing, the total is unknown.
- It accepts `--force`, and repeated `--filter` arguments for `until`, `label` and `label!=`.
- Age filters skip older records without a creation timestamp.

### Copy files

`cp` and `container cp` copy files and directories between the host and a container, whether it runs or not. They support tar streams on stdin and stdout, symlinks and hard links. They keep ownership within the rootless mapping.

`cp`, `export`, `diff` and `commit` also open files that belong to other users of the container. What `cp` writes to the host belongs to you, and what it writes to the container belongs to the container's root. With `-a`, files that go to the container keep their owners.

`cp` sees the volumes and bind mounts of the container where the container has them:

- It reads and writes them, also through a symlink in the container.
- A started container has Bocker's own `/etc/hosts`, `/etc/hostname` and `/etc/resolv.conf`.
- It refuses to write to a read-only mount, to the root filesystem of a `--read-only` container, and over a file that is a mount itself.
- It doesn't see a tmpfs, `/dev` or `/proc`, as in Docker.
- This needs a user namespace, as containers do.

### Export

`export` and `container export` archive the stored root filesystem to stdout, or atomically through `--output`. The archive includes writable changes, and does not include external mounts.

### Diff

`diff` and `container diff` compare the stored root filesystem with the original local image ID. They print `A`, `C`, and `D` for additions, changes, and deletions. They do not show live mounts, or directories where only the timestamp changed.

### Commit

`commit` and `container commit` add an OCI layer to the original local image, with deletion markers. They print the new image ID.

- They keep the environment, working directory and command that apply. They do not include live mounts.
- A tag, `--author`, `--message`, and repeated `--change` options are optional.
- By default, running containers require pause support in the runtime. Use `--no-pause` or `--pause=false` to permit writes at the same time.

### Workspaces

`workspace` mounts the current host directory at `/workspace` by default. You can set the mount path, use read-only access, control the TTY, and keep the container after it exits.

## Networking

### Default network

Containers use an isolated network namespace by default. `--network host` selects the host network.

### Manage networks

`network create`, `ls`, `inspect`, `rm`, `prune`, `connect` and `disconnect` manage user-defined bridge networks. The records are in `networks/`.

- A new network takes the next free subnet from 172.18.0.0/16 through 172.31.0.0/16, and then 192.168.0.0/20 blocks. You can also give a `--subnet` and `--gateway`.
- `--ip-range` gives containers addresses from a part of the subnet only. Without `--gateway`, the gateway is the first address of the range. `--ip` can still choose an address outside it.
- `--aux-address NAME=IP` keeps an address of the subnet from containers, for example for a router. Repeat it for more.
- `--ipam-opt KEY=VALUE` is shown by `inspect`, and changes nothing else.
- `ls` supports `-q`, `--no-trunc`, `--format` and the `name`, `id`, `label`, `driver`, `type` and `dangling` filters.
- `inspect` takes several names, and `-f`/`--format` with `json` or a Go template. It also accepts `-v`, which adds nothing without a Swarm. See [Inspect objects](#inspect-objects).
- `host` and `none` are predefined.
- `rm` and `prune` refuse networks with members.

### Connect containers

`create` and `run` accept `--network NAME` (alias `--net`), `--network-alias` and `--ip`.

- **Long form:** `--network name=NET,alias=NAME,ip=IP,mac-address=MAC,gw-priority=NUMBER`, in any order. `alias` can come more than once. Bocker refuses `ip6`, `link-local-ip` and `driver-opt`, and a setting that also has its own option, such as `--ip`.
- Each member gets the next free address, or the `--ip` address on a network with a configured subnet.
- `network connect` adds more networks, with `--alias`, `--ip` and `--gw-priority`.
- The default route goes through the network with the highest `--gw-priority`, which is 0 unless you set it and can be negative. Of equal ones, the first by name wins. An `--internal` network never has the route. `inspect` shows the priority as `GwPriority`.
- `network connect` and `disconnect` change the networks of a running container in place.
- If you disconnect the primary network, the container is on `none`.
- `--mac-address` sets the MAC address. Without it, Bocker chooses one. The container keeps it across restarts, and `inspect` shows it.
- Members of a network reach each other. Members of different networks do not.
- `--privileged` and `--cap-add SYS_ADMIN`, `NET_ADMIN` or `ALL` are refused on user-defined networks.

### Network holder

Each store has one network holder. It starts on demand, and stops 60 seconds after the last networked container.

- It owns a shared user namespace, a bridge for each network, and the network namespace of each container. Containers on user-defined networks run in this user namespace.
- If the holder stops unexpectedly, the next start connects running members again.

### Name resolution

The embedded resolver at `127.0.0.11` answers for the networks of the container.

- It answers container names, network aliases and short IDs (A, empty AAAA, PTR). It forwards other names to the resolvers of the host.
- At each start, a networked container gets a generated read-only `/etc/resolv.conf`. It also gets an `/etc/hosts` with its hostname on each address. A mount that covers one of these paths replaces it.

### Outbound access

Members of a network that is not `--internal` exchange TCP and UDP with hosts outside the networks of Bocker. The holder relays this traffic from the host, and needs `nft`.

- UDP replies come from the address that the container sent to. Idle UDP flows close after 30 s, or after 120 s when they had an answer.
- ICMP (`ping`) does not leave.
- An internal network gives no default route. A container with only internal networks gets SERVFAIL for names outside them.

### DNS options and extra hosts

`create` and `run` accept these options. Compose has the keys `dns`, `dns_search`, `dns_opt` and `extra_hosts`.

- `--dns`.
- `--dns-search` (`.` for none).
- `--dns-option` (alias `--dns-opt`).
- `--add-host HOST:IP` or `HOST=IP`. The IP can be `host-gateway`: the default-route address of the host, or `BOCKER_HOST_GATEWAY_IP`.

Where the settings go:

- **On a user-defined network:** `resolv.conf` keeps `127.0.0.11`, with the search domains and options. It adds `ndots:0` unless you set that option. The holder forwards outside names to the IPv4 `--dns` servers of the container.
- **On `none` or `host`:** the servers go into a generated `resolv.conf`.
- **Extra hosts:** `--add-host` entries are at the end of `/etc/hosts`.
- `inspect` shows `Dns`, `DnsSearch`, `DnsOptions` and `ExtraHosts` in `HostConfig`.

### Publish ports

`-p [IP:][HOST[-END]:]CONTAINER[-END][/tcp|udp]` publishes TCP and UDP ports. SCTP is rejected. It supports:

- An explicit host IP and port, or a host port that Bocker assigns.
- Matching ranges of host and container ports.
- A host range for one container port. Bocker takes the first free port.

**Address:** Bocker binds to host loopback by default. `BOCKER_PUBLISH_ADDRESS` sets another default for `-p` without an IP, `-P` and Compose `ports`. Bocker reads it when you create the container.

**`-P`/`--publish-all`** publishes the `EXPOSE` ports of the image and any `--expose` ports, on free loopback ports. It is ignored with `--network host`.

**Behavior:**

- Each UDP client gets its own flow, which closes after 90 idle seconds.
- `port` shows the active mappings with their protocol. `port NAME PORT[/PROTO]` filters them.
- The relay closes when the container exits.

## Builds

### Build images

`build` builds an image from a local Dockerfile and build context. It tags the image with each `-t`. Without `-t`, it prints the image ID. Bocker pulls missing base images.

Supported instructions: `FROM`, `RUN`, `COPY`, `ADD`, `WORKDIR`, `ENV`, `ARG`, `CMD`, `ENTRYPOINT`, `SHELL`, `USER`, `EXPOSE`, `STOPSIGNAL`, `HEALTHCHECK`, `VOLUME`, `LABEL`, `ONBUILD` and `MAINTAINER`.

- **Stages:** named stages and `--target`. The build runs only the target and the stages that it needs. In the others, it checks the form of the instructions.
- **`COPY --from`** takes the name or number of an earlier stage, or an image. Bocker pulls a missing image.
- **`ADD`** unpacks local tar archives and downloads URLs. `--checksum=sha256:DIGEST` checks a download. `--unpack` unpacks archives from URLs too, and `--unpack=false` none.
- **`ADD` of a Git repository:** `URL#REF:FOLDER`, where `URL` starts with `git://` or `ssh://`, is `user@host:path`, or is an HTTP(S) address that ends with `.git`.
  - It fetches one commit and its submodules with the `git` program. The Git settings of the user don't count.
  - `REF` is a branch, a tag or a whole commit ID. `?ref=`, `branch=`, `tag=`, `subdir=`, `commit=`, `submodules=` and `keep-git-dir=` work too.
  - `--keep-git-dir` keeps `.git`, without passwords of the URL. `--checksum` takes a commit ID.
  - SSH needs `--ssh default`, and the host in `~/.ssh/known_hosts`.
  - The Bocker VM has no `git`, so this works on Linux only.
- **`COPY`/`ADD`** take `--chown`, `--chmod`, `--link` and `--exclude=PATTERN`. `--chmod` is octal, or has letters, such as `u+x,go-w`. You can use `--exclude` more than once, and `!PATTERN` takes files back. Files from the build context belong to root, and those of `COPY --from` and of archives keep their owners.
- **`COPY --parents`** keeps the folders of each source. A `/./` in a source marks where they start.
- **Wildcards** in sources: `*`, `?` and `[a-z]`, and `**` with `--parents`. If a wildcard matches nothing, the build goes on with a warning.
- **Links:** a source that is a link gives what is behind it, except with `--parents`. A link never leads out of the build context or the stage.
- **`RUN --mount`** takes bind, cache, tmpfs, secret (with `--secret`) and ssh (with `--ssh`). Caches and secrets take `uid`, `gid` and `mode`.
- **Users:** a `RUN` step has the capabilities of `bocker run`. It can use `chown` and switch to another user, and the image keeps the owners. `WORKDIR` creates its folder for the user of the image.
- **`RUN --network`** is supported. Build steps use isolated networking by default, and can use the host network explicitly.
- **`ARG`** works with `--build-arg`.
- **Heredocs:** `RUN`, `COPY` and `ADD` take one or more, also in `ONBUILD`. `<<-` removes leading tabs. A quoted name keeps variables as they are. A `RUN` heredoc that starts with `#!` runs as a program.
- **Parser directives:** `# escape=` sets the escape character. `# syntax=` and `# check=` are comments, because Bocker has its own builder.
- **Variables:** the substitution of Docker, including `#`, `%` and `/`.
- **`EXPOSE`** ranges become one port each.
- **Large copies:** the builder warns before a `COPY` or `ADD` reads 1 GB or more from the build context. The warning names the largest part.
- **Files with holes,** such as disk images, are stored at their full size, as Docker does.
- **`.dockerignore`** follows Docker's rules: `*.md` is for the top folder only, `**/*.md` for all folders, and `!` takes files back. `NAME.dockerignore` beside a Dockerfile `NAME` is used in its place. `RUN --mount` doesn't see the files either.
- **Stdin:** `-f -` reads the Dockerfile. `build -` reads a Dockerfile, or a tar archive of the context, also with gzip or zstd. `-f` then names a file in the archive.
- **Options for `RUN`:** `--add-host`, `--shm-size` and `--ulimit`. The cache keeps steps with other values apart.
- **Output:** `-q` prints only the image ID, and the output of a step only if it fails. `--iidfile FILE` writes the image ID. A build that fails leaves no such file.
- **`--pull`** asks the registry again for each image that the build uses.
- **Engine API:** `POST /build` takes `extrahosts`, `shmsize`, `ulimits` and `pull`.
- **Other:** `--label`, and shell and JSON forms where applicable.

### Build history

The OCI history records the Dockerfile steps. It gives the filesystem size to the single stored snapshot.

### Cache build steps

The builder keeps the file changes of each `RUN`, `COPY`, `ADD` and `WORKDIR` step. It uses them again when the step and all steps before it are the same.

- **Files** count by content and permissions, not by time. Files that `.dockerignore` excludes do not count.
- **`RUN`** also depends on the environment, the user, the directory, the shell, the build arguments and the network. Secrets and cache mounts do not count.
- **Downloads** of `ADD` count by content.
- **No change:** the build gives the same image ID, and unpacks no files.
- **`--no-cache`** runs every step.
- **Size:** at most 10 GB. Bocker removes the least recently used steps first.

The cache is in `BOCKER_HOME/build-cache/layers`. Compose builds and `POST /build` use it too.

### Prune the build cache

`builder prune` removes the cached steps, and the caches of cache mounts that are not used. It accepts `-a`, `-f` and `--filter until=`/`id=`. The prompt and output are the same as Docker's.

### BuildKit: find it

`buildkit info` shows which `buildkitd` and `rootlesskit` Bocker uses, and their versions. It adds a note for a version that is not the tested pin. It also shows if `buildkitd` is running, with its PID and socket.

Bocker looks in these places:

1. `BOCKER_BUILDKITD_PATH`/`BOCKER_ROOTLESSKIT_PATH`.
2. The `@bocker/buildkit` package that the npm launcher finds, passed as `BOCKER_BUILDKIT_PACKAGE_PATH`. It must match the version of Bocker.
3. `native/buildkit-linux-<arch>/` of a checkout.
4. `PATH`.

If it finds none, the error gives the install command.

### BuildKit: start and stop

`buildkit start` runs `buildkitd` in the background, one for each store.

- **Command:** `buildkitd --rootless` under `rootlesskit --net=host --copy-up=/etc --disable-host-loopback`, detached in its own session.
- **Worker:** `--oci-worker=true`, with the youki of Bocker as `--oci-worker-binary`. It uses host networking and no containerd worker.
- **Socket:** `$XDG_RUNTIME_DIR/bocker/buildkitd.sock` (else `buildkit/buildkitd.sock` in the store).
- **Files:** `buildkit/` in the store holds:
  - `root/` and `buildkitd.log`.
  - `buildkitd.json`: PID, socket and RootlessKit path. A PID counts only while that process still runs RootlessKit.

What `start` does in each case:

- It waits up to a minute for the socket. If `buildkitd` exits, it shows the end of the log.
- If BuildKit is already running, it does not start another.
- If the last `buildkitd` is dead, it clears its record and socket.
- If another process serves the socket, it refuses.

`buildkit stop` sends SIGTERM, and SIGKILL after 15 seconds. Then it removes the record and socket.

### BuildKit: buildx builder

`buildkit start` registers the socket with `docker buildx` as the remote builder `bocker`. It does this also when BuildKit is already running.

- It runs `docker buildx create --name bocker --driver remote --driver-opt default-load=true unix://SOCKET`, without `--use`.
- It keeps a `bocker` builder with the same driver and endpoint. It removes one with another endpoint, and creates it again.
- It prints `Build with: docker build --builder bocker ... (or set BUILDX_BUILDER=bocker)`.
- Without `docker buildx`, it prints the `create` command.
- A failed `create` is an error (status 125), which says that BuildKit is running.

**With the Docker context `bocker`:** `docker build` in a context uses the builder of the same name. buildx refuses to create a builder while a context has that name. Thus, when the context exists and the builder does not, `start` does this:

1. It runs `docker context rm -f bocker`.
2. It creates the builder.
3. It creates the context again, with the same host and the description `Bocker`.
4. It runs `docker context use bocker`, if that was the current context.
5. It prints `In the Docker context bocker, docker build uses it.`

### BuildKit: start on demand

`buildkit serve [--idle-timeout DURATION] [-H unix:///PATH|vsock://:PORT] [--forward ADDRESS]` starts BuildKit at the first build.

**Start:**

1. It listens on the BuildKit socket that `start` uses (bound privately, mode 0600). Alternatively, it takes a socket from systemd (`LISTEN_FDS`/`LISTEN_PID`), and leaves it to systemd.
2. It records itself in `buildkit/serve.json` in the store.
3. It prints `bocker: BuildKit starts on demand at unix://SOCKET`.
4. It registers the buildx builder as `start` does. With a socket from systemd it does not, because `system service --install` registered it.

**Connections:**

- The first connection starts `buildkitd` as `start` does, but on `buildkit/daemon.sock` in the store. It prints `bocker: started buildkitd (PID N) at unix://…`.
- Each connection is relayed byte for byte, so the gRPC of BuildKit passes through.
- Only a connection that sends something starts `buildkitd`. Probes that connect and leave (`start`, `info`) start nothing.
- If a start fails, the log gets `could not start buildkitd:` with the end of the BuildKit log. That client is disconnected, and the next connection tries again.

**Stop:**

- `--idle-timeout` takes the duration syntax of Docker, and must be more than zero. When no connection was open for that time, it stops `buildkitd` and exits with status 0. It prints `no BuildKit connections for 10m; stopped buildkitd and exiting`.
- SIGTERM or SIGINT stop `buildkitd` and exit also.

**Conflicts:** it refuses to start while another `serve`, or a `buildkitd` from `start`, has the socket.

### BuildKit: `start`, `info` and `stop` with `serve`

- **While `serve` listens,** `buildkit start` prints `BuildKit starts on demand at unix://SOCKET (bocker buildkit serve, PID N)`, and only registers the builder.
- **With `bocker-buildkit.socket`** in the systemd user directory, and its socket present, `start` does not connect, because that makes systemd start `serve`. It prints `BuildKit starts on demand at unix://SOCKET (bocker-buildkit.socket)`, and registers the builder.
- **When something without a record answers on the socket,** `start` waits up to 3 seconds before it refuses the socket. systemd can have just started a `serve`, which then records itself.
- `buildkit info` prints the same line.
- `buildkit stop` stops the `buildkitd` behind `serve`. The next connection starts it again.

### BuildKit: in the VM and forwarded

**On another address:** `-H unix:///PATH` or `-H vsock://:PORT` serves there. Vsock works on Linux, as in the Bocker VM.

- It prints `bocker: BuildKit starts on demand on vsock port N`.
- It registers no builder, and writes no `serve.json`.
- Other values exit 125 with `--host must be unix:///PATH or vsock://:PORT, not …`.
- The init of the guest runs `buildkit serve -H vsock://:2376` (`guest/buildkit`, in its own cgroup leaf, `XDG_RUNTIME_DIR=/run/bocker`).

**Forwarded:** `--forward ADDRESS` relays each connection that sends something to the BuildKit at that address. It does not start `buildkitd`.

- `ADDRESS` is `unix:///PATH` or `vsock://CID:PORT`. Other values exit 125.
- Before it listens, it connects once, and sends nothing, so the guest starts nothing. If it cannot connect, it exits 125 with `BuildKit at ADDRESS doesn't answer: …`.
- It prints `…, forwarded to ADDRESS`, and registers the builder on the usual BuildKit socket.
- When idle, it exits with `no BuildKit connections for 10m; exiting`.
- With `BOCKER_HOST=vsock://CID:PORT`, the default is `vsock://CID:2376`. A Unix-socket `BOCKER_HOST` needs `--forward`.
- `buildkit serve` does not go through the command bridge.

With `system service --forward` beside it, `docker build` on the host builds in the guest. The image loads into the store of the guest.

## Compose

### Compose commands

`compose config`, `build`, `pull`, `create`, `up`, `watch`, `scale`, `start`, `run`, `exec`, `pause`, `unpause`, `stop`, `restart`, `kill`, `rm`, `cp`, `export`, `commit`, `attach`, `push`, and `down` manage projects within the supported Compose subset.

- Choose Compose files with `-f` or `COMPOSE_FILE`, and a project name with `-p` or `COMPOSE_PROJECT_NAME`.
- `config` prints the project as Docker does: what the files set, in the long form, with full paths and defaults. `--format json`, `-q`, `-o`, `--services`, `--images`, `--hash` and the other options of Docker work.
- `--dry-run` says what a command would do and changes nothing. It asks the registry only whether the images exist. `run`, `exec` and `attach` in the foreground and `wait` don't work with it.
- `--project-directory` sets the folder for relative paths. `--progress quiet` prints no steps. `--ansi` sets the colors of `logs`.
- `up` can select services, build or pull images, and replace containers. See [Changed services](#changed-services).
- `up --wait` runs in the background, and returns when all containers run, or are healthy if they have a health check.
  - It gives exit status 1 if one is unhealthy or ends, and leaves the containers. One that another service waits for to complete can end with status 0.
  - `--wait-timeout 60` gives up after 60 seconds.
- `create` makes the containers, and `start` starts them. `start` has `--wait` and `--wait-timeout` too. `up --no-start` does the same as `create`.
- `stop` stops services in reverse dependency order. `restart` starts them again in dependency order. `-t` sets the seconds before a kill.
- `kill` sends SIGKILL, or the signal of `-s`. `pause` and `unpause` stop and continue the processes.
- `rm` removes stopped containers after a question. `-f` does not ask, `-s` stops them first, and `-v` removes their anonymous volumes.
- `down` removes the containers and networks of the project, or of the services that you name. `-v` also removes volumes, and `--rmi local` or `--rmi all` removes images.
- `pull` gets the images of all services, or of those that you name. `--policy missing` skips images that are there.

### Changed services

`up`, `create` and `run` replace a container if its service, its name or its image changed since they made it.

- `--force-recreate` replaces the containers of the named services, changed or not. `--always-recreate-deps` also replaces those of their dependencies. `--no-recreate` replaces none.
- A new container keeps the data in named and anonymous volumes. `-V` gives it new anonymous volumes.
- If a service shares a namespace or volumes with a replaced container, its container is also replaced.
- A container from a Bocker before 0.39.0 stays, because nothing tells how its service was.
- **Orphans** are containers of services that the files no longer have, and ended containers of `compose run`. Bocker names them in a warning. `--remove-orphans` or `COMPOSE_REMOVE_ORPHANS=1` removes them. `COMPOSE_IGNORE_ORPHANS=1` hides the warning.

### Several containers for a service

A service can have more than one container. Each has a number: `shop-web-1`, `shop-web-2`.

- `scale: 3` in the file, or `deploy.replicas: 3`, sets the number. `0` is no container.
- `up --scale web=3` and `create --scale web=3` use this number in place of that of the file, until the next `up`.
- `compose scale web=3 db=2` changes the running project. `--no-deps` leaves the dependencies alone. Without it, they get the number that the file has.
- With a smaller number, Bocker removes changed containers first, and then those with high numbers. A new container gets the next number after the highest one.
- `--index N` chooses a container in `exec`, `cp`, `export`, `commit`, `attach`, `port` and `logs`. Without it, they use the running container with the lowest number. `cp` into a service copies to all its containers, and `logs` shows all.
- The name of the service, such as `web`, gives the addresses of all its containers.
- A service that waits for another waits for all its containers.
- A service with a `container_name` can have only one container.
- Two containers can't publish the same port. Give a range, such as `8080-8082:80`, or only the port of the container.

### Compose reports

These commands look at the containers of a project. They take the options of Docker, and print what it prints.

| Command | What it shows |
| --- | --- |
| `ps` | The containers that run. `-a` adds the others and those of `compose run`. `--status` selects by state |
| `logs` | The output, with the name of the container before each line. `-f` follows it until the last container ends |
| `images` | The image of each container |
| `ls` | All projects that have containers, with their states and files |
| `port SERVICE [PORT]` | Where the ports are published |
| `top` | The processes of the services |
| `stats` | The use of processor, memory, network and disk. `--aggregate` adds up each project, and `--all-projects` shows the containers of all of them |
| `events` | The events of the containers of the services |
| `volumes` | The volumes of the project, or of some services |
| `wait SERVICE...` | Waits until the containers end, and returns the status of the last one. `--down-project` removes the project after the first end |
| `version` | The version of Bocker |

- With `-p NAME` and without `-f`, they do not read a Compose file, so they work in any folder. They then know only the services that have containers.
- `logs` without names shows the services in the file whose profiles are on. `ps --orphans=false` does the same.
- After `logs`, `-f` follows the output, and after `version` it sets the format. Put the `-f` of a Compose file before the command.
- Containers have the labels of Docker Compose for their project, service, number, files and folder.

### Attached `compose up`

Without `-d`, `up` shows the output of the services until all of them end.

- Each line starts with the name of its container. `--no-log-prefix` removes the name.
- Ctrl+C stops the services, with exit status 130. A second Ctrl+C kills them.
- `--attach`, `--attach-dependencies` and `--no-attach` select the services to show.
- `--abort-on-container-exit` and `--abort-on-container-failure` stop all services when one ends or fails.
- `--exit-code-from SERVICE` returns the exit status of that service.

### Follow files with `watch`

`compose watch` follows the files that `develop.watch` of a service names, and does something when they change. It first builds and starts the services. `up --watch` does the same in an attached `up`.

```yaml
services:
  web:
    build: .
    develop:
      watch:
        - action: sync
          path: ./src
          target: /app/src
          ignore: [node_modules/]
        - action: rebuild
          path: package.json
```

| Action | What happens after a change |
| --- | --- |
| `sync` | The files are copied into all running containers of the service, and deleted files are deleted there |
| `rebuild` | The image is built again, and the service gets new containers |
| `restart` | The containers of the service restart |
| `sync+restart` | Both |
| `sync+exec` | After the copy, the command of `exec` runs in each container. `exec` has `command`, `user`, `working_dir`, `environment` and `privileged` |

- `ignore` leaves files out, and `include` takes only some. The patterns are those of `.dockerignore`, and start from `path`. What the `.dockerignore` of the build leaves out, `.git`, and the temporary files of editors do not count.
- `initial_sync: true` copies all files at the start.
- New files belong to the user of the container. They keep their modes.
- `watch --no-up` starts nothing. `--prune=false` keeps the images that a new build replaces. `--quiet` hides the output of builds.
- Ctrl+C ends `watch`, and the containers go on. It ends `up --watch` and stops the containers.
- If a build or a copy fails, Bocker says so and waits for the next change.
- A change counts when the files stay the same for about a third of a second.

### One-off Compose commands

- `compose run SERVICE [COMMAND]` starts the dependencies, and then a new container for one command.
  - The container has no ports of the service, unless you use `-P`. `-p` publishes a port.
  - `--rm` removes the container at the end. `-d` leaves it in the background.
  - `-e`, `--env-from-file`, `-v`, `-u`, `-w`, `--entrypoint`, `--name`, `--no-deps` and other options change the container.
- `compose exec SERVICE COMMAND` runs a command in the running container of a service. It accepts `-d`, `-e`, `-T`, `-u`, `-w` and `--index`.

### Files, images and output of a service

- `compose cp SERVICE:PATH PATH` and `compose cp PATH SERVICE:PATH` copy files, also if the container is stopped. `-` in place of a host path is a tar archive.
  - `-a` keeps the owners, and `-L` follows a symlink.
  - `--all` includes the containers of `compose run`.
- `compose export SERVICE` writes the files of the container as a tar archive, to a file with `-o`.
- `compose commit SERVICE [REPOSITORY[:TAG]]` makes an image of the container. It accepts `-a`, `-m`, `-c` and `-p`.
- `compose attach SERVICE` shows the output of the container until it ends, and returns its exit status. It accepts `--no-stdin`, `--detach-keys` and `--sig-proxy`.
- `compose push [SERVICE...]` publishes the images of the services that have both `image` and `build`, and skips the others.
  - `--include-deps` adds the images of the dependencies. `--ignore-missing` skips images that are not on this computer.
  - `--insecure-registry` allows plain HTTP for a registry on this computer.

`export`, `commit` and `attach` need a running container. They use a container of `compose run` if the service's own is not running.

### Several Compose files

Repeat `-f`, or put a list in `COMPOSE_FILE`. Each file is merged over the files before it, with the rules of Docker.

- Mappings are merged. Most lists are joined. `command` and `entrypoint` are replaced.
- `!reset` removes a value, and `!override` replaces it without a merge.
- Relative paths start at the folder of the first file.
- Without `-f`, Bocker finds the Compose file in the current folder or a parent folder. It also merges the override file, such as `compose.override.yml`.

### `extends` and `include`

**`extends`** gives a service the settings of another one, and its own settings are merged over them.

```yaml
services:
  web:
    extends: {file: common/base.yaml, service: base}
```

- `extends: NAME` takes a service of the same file, also one that the file includes.
- Each file is completed on its own. Later files change the result.
- Only the service is taken. The project must have the volumes, networks and secrets that it uses.

**`include`** adds the services, volumes, networks, secrets and configs of other files.

```yaml
include:
  - monitoring/compose.yaml
  - path: [db/compose.yaml, db/local.yaml]
    env_file: db.env
    project_directory: db
```

- The file that includes wins over what it includes.
- An included file uses the variables of the project, and below them those of `env_file`, or of the `.env` file in its folder. The other files don't see these, and neither do its `env_file`, its `label_file` and the build arguments without a value, as in Docker.
- The `name` of an included file is ignored.

Relative paths start from the folder of the file that has them, or from `project_directory`. Files can extend and include others, but not in a circle. Bocker reads only files of the computer.

### Compose variables

Values in a Compose file can use `$NAME` and `${NAME}`. Bocker replaces them before it reads the settings.

| Form | Result |
| --- | --- |
| `${NAME:-default}`, `${NAME-default}` | The default, if the variable is empty or unset (`:-`), or unset (`-`) |
| `${NAME:?message}`, `${NAME?message}` | An error with the message, for the same cases |
| `${NAME:+other}`, `${NAME+other}` | The other value, if the variable has a value (`:+`), or is set (`+`) |
| `$$` | A dollar sign |

- Values come from the shell first, and then from `.env` in the project folder. `--env-file` replaces `.env`, and you can repeat it.
- An unset variable becomes blank, with a warning.
- `env_file` gives variables to the container of a service. `environment` replaces them.
- `compose config` prints the project after the replacement. `--no-interpolate` keeps the variables, and `--variables` lists them.

### Shared Compose settings

- YAML anchors and merge keys (`<<: *common`) copy settings into a service or another mapping.
  - The keys of the service replace the merged keys.
  - In a list of merges, the first one wins.
- Fields that start with `x-` are permitted, and Bocker ignores them. Use them to keep shared settings.

### Compose startup order

`depends_on` sets the startup order. `up` waits for these conditions:

- `service_started` (the default).
- `service_healthy`: the health check of the dependency passes. If it becomes unhealthy or stops, `up` fails.
- `service_completed_successfully`: the dependency exits with status 0.

With `required: false`, a problem with the dependency does not stop the service.

### Compose profiles

A service with `profiles` starts only when one of its profiles is on.

- Set profiles with `--profile`, which you can repeat, or with `COMPOSE_PROFILES`. `*` sets all profiles.
- `up NAME` starts the named service without its profile.
- `down` and `ps` include the services of all profiles.

### Service settings

| Subject | What services support |
| --- | --- |
| Image | Images or [local builds](#compose-builds), `platform`, `pull_policy`, commands, entrypoints and working directories |
| Environment and order | `environment`, `env_file`, `depends_on` and `profiles` |
| Storage | Directory binds, local named volumes, `secrets`, `configs`, `tmpfs`, `volumes_from` and `devices` |
| Ports | TCP and UDP ports and ranges, and `expose` |
| Number of containers | `scale` and `deploy.replicas`. See [Several containers for a service](#several-containers-for-a-service) |
| Development | `develop.watch`. See [Follow files with `watch`](#follow-files-with-watch) |
| Supervision | `restart` policies, `healthcheck` settings, `init`, `stop_signal` and `stop_grace_period` |
| Limits | `mem_limit`, `mem_reservation`, `memswap_limit`, `cpus`, `cpu_shares`, `cpu_quota`, `cpu_period`, `cpuset`, `pids_limit`, `shm_size`, `ulimits`, and the limits of `deploy.resources` |
| Names and labels | `hostname`, `domainname`, `labels`, `label_file` and `annotations` |
| Terminal and output | `tty`, `stdin_open` and `logging` |
| Kernel and sharing | `sysctls`, `umask`, `oom_score_adj`, `ipc`, `pid`, `uts`, `cgroup`, `cgroup_parent` and `userns_mode` |
| Security | `read_only`, `cap_add`, `cap_drop`, `privileged` and `security_opt` |
| Users | `user` and `group_add` |

- They work as the options of `run` with the same meaning, and have the same limits without root. Bocker checks them before it starts a container.
- `pid` and `ipc` take `service:NAME`, and `volumes_from` takes the name of a service. That service then starts first. For `ipc`, it needs `ipc: shareable`.
- **`deploy`:** `replicas`, `resources.limits`, `resources.reservations.memory` and `restart_policy` apply. Bocker warns about the settings that are only for Swarm.
- **`pull_policy`:** `always`, `missing`, `if_not_present`, `never` or `build`. It applies when `up` or `run` makes a container. `compose run --pull` replaces it.
- `down` and `up --force-recreate` give a service its `stop_grace_period`. Without one, they wait 1 second.

### Compose builds

`build` is a folder, or a mapping with these settings of `bocker build`:

| Subject | Settings |
| --- | --- |
| Files | `context` (default: the folder of the project), `dockerfile`, `dockerfile_inline` and `target` |
| Values | `args`, `secrets` and `ssh` |
| Image | `labels` and `tags` |
| Steps | `network` (`none` or `host`), `extra_hosts`, `shm_size` and `ulimits` |
| Cache and base images | `no_cache`, `no_cache_filter` and `pull` |

- An entry of `args` without a value takes it from the variables of the project.
- `secrets` names top-level secrets. `RUN --mount=type=secret,id=NAME` reads them, or with the `target` as the ID.
- `no_cache_filter` turns the cache off for all stages.
- Bocker warns about `cache_from`, `cache_to`, `provenance` and `sbom`, and ignores them.
- `compose build [SERVICE...]` has `--build-arg`, `--no-cache`, `--pull`, `-q`, `--ssh` and `--with-dependencies`. Without the last one, it builds only the services that you name.

### Compose volumes

Named volumes are store volumes with the name `<project>_<volume>`, or with their own `name`. Thus `volume ls` shows them.

- **In a service:** `volumes` takes `SOURCE:TARGET[:MODE]`, only a target for an anonymous volume, and the long form with `type: bind`, `volume` or `tmpfs`.
  - The long form has `read_only`, `bind.create_host_path`, `bind.recursive`, `volume.nocopy`, `tmpfs.size` and `tmpfs.mode`.
  - `~` is the home folder. With the Bocker VM, it is the home folder of the computer.
- **`external: true`** uses a volume that exists. `up` stops if it does not, and `down --volumes` keeps it.
- `up` warns about a volume or network that exists but is not from the project. `down` keeps it.
- They have the labels `com.docker.compose.project` and `com.docker.compose.volume`, and their own `labels`.
- Data from the earlier `volumes/<project>/<volume>` layout moves into the volume at the next `compose up`.
- **Host folders:** the `driver_opts` `type: none`, `o: bind` and `device: /PATH` make a volume a host folder, with `driver: local` or no driver.
  - Other drivers and options are refused at load.
  - `up` refuses a project volume that exists with other options.
- `compose down` keeps the data of named volumes by default. `compose down --volumes` removes the volumes of the project that are not used, and the anonymous volumes of its containers.

### Compose networks

Services join a `<project>_default` network, unless they set `networks` or `network_mode`.

- Declared networks become `<project>_<network>`, or have their own `name`, with the labels `com.docker.compose.project` and `com.docker.compose.network`.
- They accept `driver: bridge`, `internal`, `attachable` and `labels`.
- `ipam` has `options`, and one `config` with `subnet`, `ip_range`, `gateway` and `aux_addresses`.
- `external: true` uses a network that exists. `up` stops if it does not, and `down` keeps it.
- Services list networks, or map them to `aliases`, `ipv4_address`, `mac_address`, `priority` and `gw_priority`. `mac_address` of the service is for its first network. The service name is always an alias.
- `compose down` removes the networks of the project.

### Compose secrets and configs

A top-level secret has its value from a `file` or a variable (`environment`). A config can also have it as `content`. Services get them as files:

| | Default path | With a relative `target` |
| --- | --- | --- |
| `secrets: [NAME]` | `/run/secrets/NAME` | In `/run/secrets` |
| `configs: [NAME]` | `/NAME` | In `/` |

- A `file` is a read-only bind mount. It keeps its owner and mode.
- Other values are written into the new container, with the `mode` of the service or 0444. The file belongs to root in the container. Bocker warns about another `uid` or `gid`.
- `external` ones are only for Swarm, and stop `up`.
