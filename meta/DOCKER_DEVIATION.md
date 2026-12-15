# Docker deviations

This file lists where Bocker deliberately or knowingly behaves differently from Docker for something it supports. Features Bocker lacks entirely are tracked in the [Docker CLI parity table](../docs/docker-cli-parity.md) and `docs/.scrolls/GAP_ANALYSIS.md`, not here.

The baseline is the one used by the parity table: Docker CLI 29.9.2 and Compose 2.40.3.

Each entry gives Docker's behavior, Bocker's behavior, the reason, and a way to get Docker's behavior where one exists.

## Architecture

| Feature | Docker | Bocker | Why | To get Docker's behavior |
| --- | --- | --- | --- | --- |
| Engine | A daemon (`dockerd`) runs containers and owns their state. | No daemon. Each command runs the bundled OCI runtime, and a per-container monitor supervises detached runs. State lives in `BOCKER_HOME`. | One standalone rootless binary is the project's goal. | None. |
| Running as root | Allowed, and the usual setup. | Refused: "run Bocker as a regular, non-root user". | Rootless operation is the security model. | None. |
| Installation and host systems | Docker Engine packages on Linux; Docker Desktop, a desktop app with a hidden Linux VM, on macOS and Windows. | One npm install everywhere: `@sugatoray-ai/bocker` adds a native package for Linux x86-64 or arm64. On macOS and Windows the command explains that its managed Linux VM is not available yet and exits with status 125. | npm is the single distribution channel; the managed VM is being built (`docs/design/desktop-platforms.md`). | Until the VM lands, install Bocker inside a Linux VM or a WSL2 distribution. |
| Remote client | `DOCKER_HOST` and `docker context` point the CLI at an Engine API socket; the client resolves `-e NAME` and Compose variables itself and sends API calls. | `BOCKER_HOST` points `bocker` at a `bocker guest-agent`, which runs the whole command line in the guest. The client forwards its environment (except machine-specific variables such as `PATH`, `HOME`, `TMPDIR`, `LD_*`, `XDG_*` and `BOCKER_*`). Absolute host paths outside `BOCKER_SHARES` are refused with status 125, as Docker Desktop refuses unshared mounts. | Bocker has no daemon or Engine API, so the bridge passes command lines; forwarding the environment keeps `-e NAME`, `--env-file` and Compose interpolation working. | Docker tools that need an Engine API socket can't use Bocker until the Engine API item in PLAN. |
| Engine API server | `dockerd` is a system daemon that reports its Docker version and the newest API version it supports. | `bocker system service` is a per-user process on a private Unix socket. It reports Bocker's version and API version 1.47, the storage driver `bocker`, the runtime `youki`, and empty Swarm, plugin and build details. Containers keep running when it stops. | Bocker is daemonless and rootless; 1.47 is the schema its handlers follow. | Clients negotiate down to 1.47 by themselves. Set `DOCKER_HOST=unix://$XDG_RUNTIME_DIR/bocker/docker.sock`. |
| Engine API changes | `POST /containers/create` takes every container setting; `update` changes every resource limit. | Create maps the fields that have a `bocker create` flag and ignores the rest (for example `Hostname`, `Domainname`, `MacAddress`, `Devices` and `LogConfig`). An `Entrypoint` of several words keeps the first as the entrypoint and puts the others before `Cmd`. `NetworkMode` `default` means `none`. `update` changes memory, CPU and PIDs limits and the restart policy. | Bocker's container settings are its CLI flags. | Set other settings with `bocker create` flags where they exist. |
| Engine API streams | `dockerd` reports events for every object type, keeps exec instances with the container, and accepts identity tokens in `X-Registry-Auth`. It keeps its last 1000 events in memory. `docker events` prints times in local time. | Events come from the store's event log, so history and `since` work for the events Bocker records: container create, start, die, kill, stop, restart, pause, unpause, rename, update and destroy, and image tag, untag, delete, import, load and pull. There are no network, volume or exec events yet, nor container `commit`, `exec_*` or `health_status`; a build or commit shows only as a `tag`. The log keeps about 2 MiB (two files) and survives restarts, which Docker's does not. `bocker events` prints times in UTC. Exec instances live in the service's memory, and `ExecIDs` stays null. `X-Registry-Auth` is used for a username and password; an identity token is ignored, and saved logins apply. | Network, volume and exec events, and saved exec sessions, are slices 2 and 3 of `docs/design/engine-api-events.md`. Bocker doesn't support identity tokens yet. | Watch containers and images; log in with a password, or with `bocker login`. |
| Engine API builds | `docker build` uses BuildKit (`/session`, `/grpc`) through the buildx plugin whenever it is installed; the server can't turn that off. | `POST /build` is the classic builder endpoint only, run by Bocker's builder, which takes `t` (any number, or none), `target`, `labels`, `buildargs`, `dockerfile`, `networkmode` and `q`. There is no BuildKit endpoint and no build cache API. Builder gaps behind it: no `--chown`, `--chmod` or `--link` on `COPY`/`ADD`, no `ONBUILD`, no `RUN --mount`, and no `${VAR#…}`, `${VAR%…}` or `${VAR/…}` forms. | BuildKit is a gRPC protocol with its own solver; serving it means implementing it or running real BuildKit behind the service (see PLAN). | Run `DOCKER_BUILDKIT=0 docker build ...`. |
| Engine API objects | `dockerd` lists the `bridge` network, finds an image's descendants through the local parent chain, and keeps the registry digests of every image it pulled. | `/networks` has no `bridge`, and predefined networks report `Created` as Docker's zero time. `HostConfig.NetworkMode` defaults to `none`. The `ancestor` filter counts an image as built on another when its layers extend the other's. `RepoDigests` lists the digests a registry gave at `pull` or `push` (a list's digest when the tag named a list); images pulled by earlier Bocker releases have none until pulled again. `isolation=default` and `is-task=false` match every container. | Rootless Bocker has no bridge, and its store keeps no parent chain. | Use `--network host` or a user-defined network; pull an image again to record its digest. |
| Platforms | Runs foreign architectures through emulation such as QEMU and binfmt. | Refuses to create a container for a platform the host cannot run. | No emulation is bundled. | None. Pull other platforms only to save or push them. |

## Users and file ownership

| Feature | Docker | Bocker | Why | To get Docker's behavior |
| --- | --- | --- | --- | --- |
| Container root | Host root, unless user namespaces are configured. | Always the invoking user. | Rootless user namespace. | None. |
| Non-root container users | Use the image's IDs directly. | Map through the invoking user's `/etc/subuid` and `/etc/subgid` ranges, and need `newuidmap` and `newgidmap`. | Rootless user namespace. | Add a subordinate range (see the package README). |
| Image file ownership | Kept as stored in the layers. | Every image file is owned by the invoking user, so other container users see root-owned files. | Layers are unpacked outside the user namespace. | None yet; tracked in PLAN. |
| Volume copy-up | Copies files with their owners. | Copies permissions but not owners. | Same as above. | None. |

## Security defaults

| Feature | Docker | Bocker | Why | To get Docker's behavior |
| --- | --- | --- | --- | --- |
| Capabilities | Starts with Docker's default set of 14 capabilities. | Starts with none. | Least privilege. | `--cap-add` for each capability needed, or `--privileged`. |
| `no-new-privileges` | Off by default. | On by default. | Least privilege. | `--security-opt no-new-privileges=false`. |
| Seccomp | Docker's default allowlist profile. | A blocklist filter that denies mount, namespace, keyring, BPF, `ptrace`, `perf_event_open`, `userfaultfd`, `open_by_handle_at` and io_uring calls and allows the rest. Profile files are not accepted. | No profile loader yet. | `--security-opt seccomp=unconfined` removes the filter. |

## Networking and ports

| Feature | Docker | Bocker | Why | To get Docker's behavior |
| --- | --- | --- | --- | --- |
| Default network | The `bridge` network, with outbound access. | An isolated namespace with loopback only and no outbound access (`none`). There is no `bridge` network. | Rootless containers cannot create a host bridge. | `--network host` for outbound access. |
| User-defined networks: outbound access | Members reach the internet through NAT on the bridge, for every protocol. A refused connection fails at connect time. | TCP and UDP leave through userspace relays in the network holder, and DNS through `127.0.0.11`. ICMP doesn't, so `ping` fails. A refused or unreachable TCP destination resets a connection the container already saw as open. UDP replies are accepted only from the address the container sent to. There is no broadcast or multicast. A closed UDP port shows as a timeout, not `ECONNREFUSED`. Idle UDP flows close after 30 s, or 120 s once answered, and at most 4096 are open. Needs `nft` with `tproxy` on the host; without it the holder logs "no outbound access" and members stay local. Each relayed TCP connection uses two holder threads, with no limit. | Rootless: Bocker can't route or masquerade on the host. The holder intercepts traffic with nftables in its own namespace and opens the connections from the host's (see `docs/design/networks-b3.md` and `networks-b3-udp.md`). Relaying `ping` would need the host to allow unprivileged ping sockets (`net.ipv4.ping_group_range`), which many hosts don't. It was deferred, as mostly diagnostic. | `--network host` for ICMP or hosts without `nft`. |
| `--internal` networks | No default route through the network, and the embedded DNS doesn't forward outside names for containers with only internal networks (Docker 26 and later). | The same. The SERVFAIL answer for outside names is assumed to match Docker's. | — | — |
| User-defined networks: shared user namespace | Each container has its own user namespace only with userns-remap, and none by default. | Every container on a user-defined network runs in one user namespace per store, owned by a helper process (the network holder). The holder's ID mapping is fixed when it starts: a change to `/etc/subuid` or `/etc/subgid` applies after it stops, 60 seconds after the last networked container. Without `newuidmap` and `newgidmap`, only container root is mapped, so a networked container with another user is refused at start. | A rootless process can join a network namespace only with the user namespace that owns it. | Install the `uidmap` package for non-root container users. |
| User-defined networks: addresses | A new address at each start, unless `--ip` is given. | The address assigned when the container joins the network, kept across restarts. | Simpler, and nothing relies on Docker's reallocation. | `network disconnect` and `connect` to get a new address. |
| `--add-host NAME:host-gateway` | The default bridge's gateway, or the daemon's `host-gateway-ip`. | The host's address on its default route, or `BOCKER_HOST_GATEWAY_IP`, worked out at each start. From a user-defined network it is reached through outbound TCP. | There is no `docker0` bridge on the host. | `BOCKER_HOST_GATEWAY_IP=IP`. |
| `--dns`, `--dns-search`, `--dns-option` without a user-defined network | A generated `resolv.conf` for every container. | An isolated or host-network container gets a generated `resolv.conf` only when one of these is given; the host's nameservers, search domains and options fill whatever isn't. Otherwise an isolated container keeps the image's file and a host-network one gets the host's. `--add-host` alone gives an isolated container a localhost `hosts` file with its entries, and a host-network one the host's `/etc/hosts` with its entries. | Bocker's isolated containers have no network to resolve through, so a resolver file only matters when asked for. | — |
| Embedded resolver | Answers names on the container's networks at `127.0.0.11` and forwards the rest through the daemon. | The same, from the network holder: names, aliases and short IDs, A, AAAA (empty) and PTR, forwarded to the container's `--dns` servers, or else to the host's IPv4 resolvers as read when the holder starts. IPv6 `--dns` servers are written nowhere on a user-defined network and never forwarded to; with only IPv6 servers, outside names get SERVFAIL. | Implemented from Docker's documented behavior; the holder reads `/etc/resolv.conf` once. | Restart the networked containers after changing the host's resolvers. |
| Privileged containers on user-defined networks | Allowed. | `create`, `run`, `network connect` and Compose refuse a container with `--privileged`, `--cap-add SYS_ADMIN`, `--cap-add NET_ADMIN` or `--cap-add ALL` on a user-defined network. Compose services join `<project>_default` unless they set `network_mode`, so a `privileged` service needs `network_mode: none` or `host`. | Members of a user-defined network share one user namespace, and those capabilities would give a container power over the bridges and the other members' endpoints. | Use `--network none` or `--network host` for such a container. |
| `/etc/hosts` on user-defined networks | Lists the container's hostname on its primary address. | Lists the hostname on each of its addresses, primary first. | Harmless and simpler. | None needed. |
| Network drivers and options | `bridge`, `overlay`, `macvlan`, `ipvlan` and plugins, with `-o` driver options and IPv6. | Only `bridge`. `-o`, other drivers and IPv6 subnets are rejected. | Rootless networking cannot provide them. | None. |
| Connecting `none` containers | Docker refuses to connect a container on `none` to another network. | Allowed; the container keeps `none` as its mode and joins the network at its next start. | Kept from the first networks slice. | Recreate the container with `--network`. |
| Compose default network | `<project>_default` with outbound access. | `<project>_default` with outbound TCP only, like any user-defined network. | Same as above. | `network_mode: host` on a service. |
| `-p` without an IP | Listens on all interfaces, both `0.0.0.0` and `[::]`. | Listens on `127.0.0.1`. | Keeps services off the network unless asked. | Set `BOCKER_PUBLISH_ADDRESS=0.0.0.0` (or `::`), or write the IP in the `-p` value. |
| `-P` / `--publish-all` | Listens on all interfaces. | Listens on `127.0.0.1`, or on `BOCKER_PUBLISH_ADDRESS`. | Images often expose services that were never meant to face a network. | `BOCKER_PUBLISH_ADDRESS=0.0.0.0`. |
| Compose `ports` without an IP | All interfaces. | `127.0.0.1`, or `BOCKER_PUBLISH_ADDRESS`. | Same as `-p`. | Same as `-p`. |
| Published address timing | Daemon setting, applied at container start. | `BOCKER_PUBLISH_ADDRESS` is read when the container is created and stored with it. | Rules are saved in the container record. | Recreate the container after changing it. |
| Port forwarding | iptables rules, which bypass host firewalls such as ufw. | A userland relay process listens on the host port, so host firewall rules still apply. | Rootless containers cannot change iptables. | None. |
| SCTP | Supported for `-p` and `-P`. | Rejected by `-p`; skipped by `-P`. | Not implemented in the relay. | None. |
| Relay limits | No fixed per-port limit. | At most 128 concurrent TCP connections and 128 UDP flows per published port. UDP flows close after 90 idle seconds, as in Docker's userland proxy. | Bounds the relay's threads. | None. |

## Volumes and mounts

| Feature | Docker | Bocker | Why | To get Docker's behavior |
| --- | --- | --- | --- | --- |
| `z` and `Z` options | Relabel for SELinux. | Accepted and ignored. | Relabeling has no effect in a rootless user namespace. | None. |
| Volume drivers | Plugins and `local` driver options such as NFS or tmpfs through `-o`. | Only `local`. `-o` and other drivers are rejected. | A rootless runtime cannot mount those sources. | Use `--tmpfs` or `--mount type=tmpfs` for memory-backed storage. |
| `--mount` keys | Also `bind-propagation`, `bind-recursive=writable` and `readonly`, `volume-driver`, `volume-opt`, `volume-subpath` and others. | These fail with "unexpected key". | Not implemented. | None. |
| `compose down --volumes` | Removes the project's volumes. | Removes the project's volumes that no remaining container uses. | Refuses to pull a volume from under another container. | Remove the other container first. |

## Container lifecycle and output

| Feature | Docker | Bocker | Why | To get Docker's behavior |
| --- | --- | --- | --- | --- |
| Restart after reboot | The daemon restarts `always` and `unless-stopped` containers. | Nothing restarts containers after a reboot. `unless-stopped` behaves like `always`. | No daemon. | Start containers from a user service manager. |
| Supervision scope | Every container. | Restart policies and health checks run only for detached and TTY runs, under the monitor. | Foreground non-TTY runs have no monitor. | Run with `-d`. |
| `inspect` layout | Prints a JSON array of Docker's object layout, for containers, images, networks and volumes. | Prints a JSON array of Bocker's own container layout (`container`, `state`, `config`, `ports`, `restart_count`, `health`), and inspects containers only; use `image`, `network` or `volume inspect` for the others. `--format` is not supported. | The record format grew independently. | None. |
| `ps` | Columns CONTAINER ID, IMAGE, COMMAND, CREATED, STATUS, PORTS and NAMES; `--format`, `--filter`, `-n`, `-l` and `-s`; STATUS shows `Restarting` during a restart backoff, and PORTS also lists exposed ports that are not published. | Same columns and status wording, with `-a`, `-q` and `--no-trunc`. Other flags are missing. A container waiting to restart shows `Exited`, and PORTS lists only published ports. | Exposed ports are not kept with the container, and restart backoff lives in the monitor. | None. |
| `compose up` | Runs attached by default. | Requires `-d`. | Attached Compose output is not implemented. | Use `compose up -d` and `compose logs`. |

## Images, builds and registries

| Feature | Docker | Bocker | Why | To get Docker's behavior |
| --- | --- | --- | --- | --- |
| Build layers | One layer per filesystem-changing instruction, with BuildKit caching. | One flattened layer; history records each step with zero bytes. | Simple builder without a cache. | None. |
| `login` and `logout` | Write to Docker's config or credential helper. | Write only to Bocker's store. Docker's helpers and plaintext entries are read, not written. | Avoids changing another tool's credentials. | Log in with `docker login` to share credentials with both. |
| `search` | Uses the registry's v1 search API. | Falls back to the registry's repository catalog when v1 search is missing; those results have no description or stars. | Lets search work against Bocker Registry and other registries. | None needed. |
| `manifest push` | Copies entries from other repositories by mounting their blobs. | Refuses lists with entries from other repositories. | Cross-repository mounts are not implemented. | Push all entries to the list's repository first. |

## Bocker-only additions

These have no Docker counterpart, so they cannot conflict, but scripts written for Docker will not use them: `workspace`, `registry serve`/`registry gc` with the dashboard, `BOCKER_HOME`, `BOCKER_PUBLISH_ADDRESS`, `BOCKER_REGISTRY_PORT`, and `BOCKER_SUBUID_FILE`/`BOCKER_SUBGID_FILE`.

## Keeping this file current

Add, change or remove an entry in the same change that introduces, alters or removes a deviation. Note it in the PR as a decision for review. If a deviation becomes a missing feature, or the reverse, move it between this file and the parity table.
