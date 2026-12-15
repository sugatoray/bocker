# Docker Engine API server

Status: accepted. Slices E1 to E4 are done; E5 is next.

## Goal

Tools that speak the Docker Engine API should work with Bocker. These include the `docker` CLI with `DOCKER_HOST` or `docker context`, Docker Compose v2, Docker SDKs, IDE extensions and Testcontainers. Today they can't, because Bocker has no daemon and no API socket. The `bocker` command does the engine's work itself for one command line.

## Design

- **`bocker system service`** serves the Engine API over HTTP/1.1 on a Unix socket, as `dockerd` and `podman system service` do.
  - `--host unix:///PATH` names the socket. The default is `$XDG_RUNTIME_DIR/bocker/docker.sock`, or `docker.sock` in the Bocker store when `XDG_RUNTIME_DIR` is unset.
  - The socket is mode 0600, because whoever can reach it can run containers as the user.
  - No TCP listener until the TLS slice.
  - The server runs in the foreground until stopped. Starting it on demand is part of E6.
- **One process, the same store.** Handlers call the same store and container code as the CLI, in the server process, so the CLI and the API see the same images and containers and share the store's locks. Long operations (pull, build, attach, logs) stream from their own threads.
- **API version.** The server reports API version 1.47 (Docker Engine 27), the schema the handlers follow, and accepts 1.24 and later:
  - `/_ping` and `/version` say so, and clients negotiate down to it.
  - Paths may carry a version prefix (`/v1.47/containers/json`). A version above 1.47 or below 1.24 gets status 400 with Docker's message.
  - Raising the version is a deliberate change, with tests for the fields it adds.
- **Errors** use Docker's shape, `{"message": "..."}`, with Docker's status codes: 400 bad parameter, 404 no such object, 409 conflict, 500 otherwise. An unknown path gets 404 `{"message":"page not found"}`.
- **Responses** carry `Api-Version`, `Docker-Experimental: false`, `Ostype: linux` and `Server: Bocker/<version> (linux)`.
- **Values Bocker can't give** (Swarm, plugins, storage driver details) are empty or zero, with the meaning Docker gives an empty value, and are listed in `meta/DOCKER_DEVIATION.md`.

## Slices

Each slice starts with failing tests in `tests/packages/bocker/engine_api.rs`. These tests use raw HTTP over the socket, and also the real `docker` CLI when one is installed (`DOCKER_HOST=unix://...`). The CLI checks skip when `docker` is missing. No Docker daemon is needed or used.

| Slice | Endpoints | Red tests first |
|---|---|---|
| E1 | `system service`, `/_ping` (GET, HEAD), `/version`, `/info`, version prefixes, errors | Raw HTTP: ping body and headers, version fields, prefixed paths, too new and too old versions, unknown path, image and container counts in `info`, socket mode. `docker version` and `docker info` against Bocker. |
| E2 | Read-only objects: `GET /images/json`, `/images/{name}/json`, `/images/{name}/history`, `/containers/json` (with `all` and `filters`), `/containers/{id}/json`, `/networks`, `/networks/{id}`, `/volumes`, `/volumes/{name}`, `/system/df` | `docker images`, `ps -a`, `inspect`, `network ls` and `inspect`, `volume ls` and `inspect` match the Bocker CLI's view of the same store. Unknown names give 404. |
| E3 | Changes without streams: `containers/create`, `start`, `stop`, `restart`, `kill`, `pause`, `unpause`, `wait`, `rename`, `update`, `DELETE /containers/{id}`, `containers/prune`, `images/{name}/tag`, `DELETE /images/{name}`, `images/prune`, network and volume create, delete and prune, network connect and disconnect | `docker run -d`, `stop`, `rm`, `rename`, `update`, `tag`, `rmi` and the network and volume commands change the store as the Bocker CLI would. A conflict gives 409. The runtime tests use the existing disposable runtime fixture. |
| E4 | Streams: `images/create` (pull progress as JSON lines), `containers/{id}/logs` (Docker's multiplexed frames, `follow`), `attach` and `exec` with connection hijacking (`Upgrade: tcp`), `exec/{id}/start`, `resize`, `/events` (container and image events) | `docker pull` progress, `logs -f`, `run --rm` with output, `run -it` and `exec -it` in a pseudo-terminal with resize, and `events` seeing a start and a stop. |
| E5 | Images by archive and build: `/build` (tar context), `images/load`, `images/get`, `images/{name}/push`, `/auth`, `commit` | `docker build`, `save` and `load`, `push` to `bocker registry serve`, `login`. Docker Compose v2 smoke test: `docker compose up -d`, `ps`, `logs` and `down` on a two-service project. |
| E6 | Reach and lifecycle: the guest agent serves the API on vsock, and the macOS and Windows clients expose it as a host socket; `docker context` setup; starting the service on demand; TLS on TCP | A `docker context` pointing at the guest's socket runs `docker run --rm` through the bridge, in the QEMU guest test. TLS: a client certificate is required. |

Contexts, plugins and Swarm endpoints stay outside these slices. Plugins and Swarm are separate PLAN items.

## Docker differences

- **Lifetime.** The server is a per-user process the user starts, not a system daemon. Containers keep running when it stops, because Bocker's per-container monitors own them, as they do for the CLI.
- **Version.** Bocker reports its own version, and API version 1.47 whatever Docker version the client is.
- **Driver.** `info` reports the storage driver as `bocker`, and `rootless` and `seccomp` in its security options.
- **Objects (E2).** The documents follow Docker's shapes from the same store records the CLI reads, with these differences:
  - There is no `bridge` network; `/networks` lists `host`, `none` and user-defined networks. Predefined networks have Docker's zero time as `Created`, because the CLI parses it.
  - `HostConfig.NetworkMode` is `none` by default.
  - `Containers` in `/images/json` is -1, as Docker gives it without `shared-size`; `/system/df` counts containers per image.
  - The `ancestor` filter counts an image as built on another when its layers extend the other's, because the store keeps no parent chain.
  - `RepoDigests` lists what registries gave at `pull` and `push`; images pulled by earlier releases have none until pulled again.
  - Filters are Docker's: images `dangling`, `label`, `reference`, `before`, `since`, `until`; containers `id`, `name` (a regular expression), `label`, `status`, `ancestor`, `before`, `since`, `exited`, `health`, `network`, `volume`, `publish`, `expose`, `is-task`, `isolation`; networks `name`, `id`, `driver`, `label`, `type`, `scope`, `dangling`; volumes `name`, `driver`, `label`, `dangling`. Other keys get 400 `invalid filter '<key>'`.
- **Changes (E3).** The handlers in `src/engine_api/write.rs` call the store code of the matching `bocker` command, and container, image, network and volume prune share one function with the CLI.
  - `POST /containers/create` turns Docker's body into `bocker create` arguments and parses them with the CLI's clap definition, so validation and errors match the CLI. Fields with no Bocker flag are ignored. An `Entrypoint` of several words keeps the first as `--entrypoint` and puts the others before `Cmd`. `NetworkMode` `default` means `none`. `AutoRemove` arrived with E4 (below). Create doesn't pull: a missing image gets 404 `No such image: X:latest`, and the Docker CLI pulls, as with `dockerd`.
  - Docker's statuses: 304 for starting a running container or stopping a stopped one; 409 for name conflicts, killing or pausing a stopped container, unpausing one that isn't paused, removing a running container without `force`, and removing an image a container uses without `force` (or ever, while it runs); 403 for removing a predefined network or one with members, and for connecting twice or disconnecting a container that isn't connected.
  - `wait` conditions arrived with E4 (below). `update` takes memory, CPU and PIDs limits and the restart policy, and container documents now show the limits in `HostConfig`.
  - Prune filters are Docker's: containers and networks `until`, `label`, `label!`; images also `dangling`; volumes `label`, `label!` and `all` (without `all`, only anonymous volumes, which only containers make).
  - `DELETE /images` checks containers as Docker does, but `bocker rmi` doesn't yet (a CLI gap).
- **Streams (E4).** tiny_http's upgraded connection can't be read and written at once, so the service has its own small HTTP layer (`src/engine_api/http.rs`): one request per connection (`Connection: close`), chunked bodies for streams, and hijacking with `101 UPGRADED` when the client asks for `Upgrade: tcp` (200 otherwise). Streaming handlers live in `src/engine_api/stream.rs`, `exec.rs` and `events.rs`.
  - `logs` and `attach` read the monitor's `output.frames` and send Docker's multiplexed frames, or the raw bytes for a terminal. `attach` follows the current execution, or the next one when the container isn't running, so a client can attach before `start`; `logs=1` replays first. Input goes to the execution's FIFO. With `StdinOnce`, the FIFO's only lasting writer is a keeper the monitor holds, which it drops when the first client closes its input, so the workload sees end of input.
  - `wait` sends its response head at once, as `dockerd` does: the Docker CLI waits for it before it sends `start`. `next-exit` waits for the current execution, or the next. `removed` waits for the container to go, and reports the exit code that removal recorded in `<store>/exits/<id>` (kept ten minutes).
  - `AutoRemove` writes the monitor's `remove-on-exit` marker. A workload that exits while `start` still holds the container's lock is removed by `start` once it lets go.
  - `exec` instances live in the service's memory. Start runs the command through the runtime's `exec`, with pipes, or with a new terminal for `Tty`; `Detach` runs it in the background.
  - `POST /images/create` pulls with Bocker's registry client on a thread (`src/engine_api/pull.rs`) and streams Docker's lines as layers arrive: `Pulling from`, `Pulling fs layer`, `Downloading` with byte counts, `Verifying Checksum`, `Download complete`, `Pull complete`, `Digest` and `Status`. A failure before any progress gets an HTTP status (404 for a missing manifest, 401 for refused access). A username and password in `X-Registry-Auth` replace saved logins for that pull. Registries on loopback addresses are insecure, as in Docker. With `fromSrc` (`-` for the request body, or a URL) it imports a root filesystem as `bocker import` does.
  - `GET /events` compares snapshots of the store every 100 ms and reports the differences as container and image events.
  - Detach keys apply to any attached input, terminal or not, as in Docker.
  - Docker differences: events have no history (`since` adds nothing), changes undone within one poll aren't seen, and only container and image events exist; exec instances vanish when the service stops and containers' `ExecIDs` stay null; identity tokens in `X-Registry-Auth` are ignored. The event log and saved exec sessions that would remove the first two are designed in [`engine-api-events.md`](engine-api-events.md).
  - Request bodies are read into memory, which is fine for JSON and small imports; builds in E5 need them streamed.

## Removing the E2 deviations

Status: items 1 to 4 are done (commits `31db183`, `3771fa9`, `c6f611f`); item 5 stays as designed.

Four of the five "Engine API objects" deviations can be removed; the missing `bridge` network should stay. Reviewed after E2, ordered by effort. Each one gets failing tests first, and removing it deletes its part of the `meta/DOCKER_DEVIATION.md` row and is called out in the PR.

1. **`SizeRw` in `/system/df` (easy).** `container_files::writable_size` already compares a container with a fresh copy of its image (`bocker diff` and container prune use it). Use it instead of the whole root filesystem, so `SizeRw` counts only added and changed files. It rebuilds the image in a temporary directory per container, so `df` slows as containers accumulate; Docker's `df` is slow too.
2. **`Entrypoint` and `Cmd` (easy).** `create` joins the entrypoint (`--entrypoint` or the image's `Entrypoint`) with the command (the arguments or the image's `Cmd`) and keeps only the result. The record keeps `entrypoint_override` and the image keeps its `Entrypoint`, so the API can split the stored arguments again: the entrypoint is the prefix, the rest is `Cmd`. Old records work the same way. Only when the image has been deleted does the API fall back to today's whole-command `Cmd`.
3. **Filters (moderate).** Volumes already take every Docker filter. Networks lack `dangling`; images lack `until`. Containers lack `ancestor`, `before`, `since`, `exited`, `health`, `network`, `volume`, `publish` and `expose`, all answerable from stored records. `isolation` (Windows) and `is-task` (Swarm) can be accepted and match nothing. `name` should be a regular expression, as in Docker, which needs the `regex` crate (its `regex-automata` and `regex-syntax` are already in `Cargo.lock`). `bocker ps` has no `--filter` yet and could share the same matching.
4. **`RepoDigests` (moderate, store change).** `pull` verifies each manifest digest and `push` computes one, but neither saves it. Add a field to the store index, read with a default so old stores still load, and report `repo@sha256:...` for images that came from or went to a registry. Imported and built images stay without, as in Docker. Pulling a tag that names a platform list should record the list's digest, as Docker reports; a test pins that.
5. **No `bridge` network (keep).** Docker's `bridge` needs root to make a host bridge. Bocker's equivalent is a user-defined network, and making it the default would put every container in one shared user namespace, refuse `--privileged` containers by default, require `nft` and `uidmap` everywhere, and still not carry `ping`. A possible middle ground is accepting `bridge` as an opt-in name for an ordinary Bocker network, with `none` still the default, only if a tool needs the name. The zero `Created` time of the predefined networks is cosmetic and stays.
