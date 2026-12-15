# Docker Engine API server

Status: accepted. Slices E1 and E2 are done; E3 is next.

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
  - A container's whole command is `Config.Cmd` and `Entrypoint` is null, because Bocker stores the resolved command, not the split. `HostConfig.NetworkMode` is `none` by default.
  - `RepoDigests` is empty and `Containers` in `/images/json` is -1, as Docker gives it without `shared-size`; `/system/df` counts containers per image.
  - Each container has its own copy of its image, so `/system/df` reports the whole root filesystem as `SizeRw`.
  - Filters: images take `dangling`, `label`, `reference`, `before` and `since`; containers `id`, `name`, `label` and `status`; networks `name`, `id`, `driver`, `label`, `type` and `scope`; volumes `name`, `driver`, `label` and `dangling`. Other keys get 400 `invalid filter '<key>'`. `name` matches a substring, not a regular expression.
