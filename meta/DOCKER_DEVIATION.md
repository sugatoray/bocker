# Docker deviations

This file lists each supported feature that behaves differently from Docker, whether by decision or as a known difference. It does not list features that Bocker does not have. For those, see the [Docker CLI parity table](../docs/docker-cli-parity.md) and `docs/.scrolls/GAP_ANALYSIS.md`.

The baseline is the same as in the parity table: Docker CLI 29.9.2 and Compose 2.40.3.

Each entry has these parts:

- **Docker:** what Docker does.
- **Bocker:** what Bocker does.
- **Why:** the reason for the difference.
- **To get Docker's behavior:** what to do, if there is a way.

| Section | Subject |
| --- | --- |
| [Architecture](#architecture) | The engine, installation, remote use, the Engine API and BuildKit |
| [Users and file ownership](#users-and-file-ownership) | Container users and the owners of files |
| [Security defaults](#security-defaults) | Capabilities, privileges and seccomp |
| [Networking and ports](#networking-and-ports) | Networks, DNS and published ports |
| [Volumes and mounts](#volumes-and-mounts) | Volumes, `--mount` and Compose volumes |
| [Container lifecycle and output](#container-lifecycle-and-output) | Restarts, `inspect`, `ps` and `compose up` |
| [Images, builds and registries](#images-builds-and-registries) | The builder, caches, login and manifests |
| [Bocker-only additions](#bocker-only-additions) | Commands and variables that Docker does not have |

## Architecture

### Engine

- **Docker:** a daemon (`dockerd`) runs containers and owns their state.
- **Bocker:** there is no daemon.
  - Each command runs the bundled OCI runtime.
  - A monitor for each container supervises detached runs.
  - State is in `BOCKER_HOME`.
- **Why:** the goal of the project is one standalone rootless binary.
- **To get Docker's behavior:** none.

### Running as root

- **Docker:** allowed, and the usual setup.
- **Bocker:** refused, with "run Bocker as a regular, non-root user".
- **Why:** rootless operation is the security model.
- **To get Docker's behavior:** none.

### Installation and host systems

- **Docker:** Docker Engine packages on Linux. On macOS and Windows, Docker Desktop: a desktop app with a hidden Linux VM.
- **Bocker:** one npm install everywhere, `@sugatoray-ai/bocker`.
  - On Linux x86-64 or arm64, it adds a native package.
  - On macOS and Windows, it adds a client. The first container command downloads and starts the managed Linux VM.
- **Why:** npm is the single distribution channel. [`docs/design/desktop-platforms.md`](../docs/design/desktop-platforms.md) has the design of the VM.
- **To get Docker's behavior:** none.

### Remote client

- **Docker:** `DOCKER_HOST` and `docker context` point the CLI at an Engine API socket. The client resolves `-e NAME` and Compose variables itself, and sends API calls.
- **Bocker:** `BOCKER_HOST` points `bocker` at a `bocker guest-agent`, which runs the whole command line in the guest.
  - On macOS and Windows, `bocker` does this by default with the Bocker VM. It starts the VM when necessary. It shares the home folder (vfkit) or each drive (WSL).
  - The client forwards its environment, except variables that are specific to the machine, such as `PATH`, `HOME`, `TMPDIR`, `LD_*`, `XDG_*` and `BOCKER_*`.
  - Absolute host paths outside `BOCKER_SHARES` are refused with status 125. Docker Desktop also refuses mounts that are not shared.
- **Why:** Bocker has no daemon, so the bridge passes command lines. The forwarded environment lets `-e NAME`, `--env-file` and Compose interpolation work.
- **To get Docker's behavior:** for Docker tools, run `bocker system service --forward vsock://CID:2375`. This is the default with `BOCKER_HOST=vsock://CID:PORT`. It serves a host socket for the Engine API of the guest.

How the forwarded socket behaves:

- **Bind-mount paths:** with `BOCKER_SHARES` set, the service changes the paths in create requests to those of the guest. It refuses paths that are not shared, as the bridge does.
- **Docker socket mounts:** these point at the socket of the guest, `/run/bocker/docker.sock`. Docker Desktop also points them at the socket of its VM.
- **Container inspect and lists:** these show bind sources as host paths. A socket mount shows the socket path of the guest.
- **On macOS:** the service forwards to the vfkit VM by default.
- **On Windows:**
  - The service uses `npipe:////./pipe/bocker_engine`. Docker Desktop uses `docker_engine`, with the `desktop-linux` context.
  - It creates no Docker context, so set `DOCKER_HOST`.
  - Each connection starts a relay through `wsl.exe`. WSL can stop an idle distribution, so exec IDs and event streams do not outlive it.

### Engine API server

- **Docker:** `dockerd` is a system daemon. It reports its Docker version, and the newest API version that it supports.
- **Bocker:** `bocker system service` is a process for each user, on a private Unix socket.
  - It reports the version of Bocker, API version 1.50, the storage driver `bocker` and the runtime `youki`. Swarm, plugin and build details are empty.
  - Containers continue to run when it stops.
  - On its default socket, it creates the Docker context `bocker`, but does not switch to it. Docker Desktop creates `desktop-linux` and makes it current.
  - `bocker system service --install` adds systemd *user* units (`bocker.socket`, `bocker.service`) on request. The packages of Docker install system units.
  - The installed service exits after 10 minutes with no open connection. `dockerd` continues to run.
- **Why:**
  - Bocker is daemonless and rootless.
  - The handlers follow the 1.50 schema. They leave out its optional `Descriptor` and `ImageManifestDescriptor`.
  - Because Bocker does not switch the context, a real Docker installation on the same machine stays in charge until the user chooses.
- **To get Docker's behavior:**
  - Clients negotiate down to 1.50 without help.
  - To start the service on demand, run `bocker system service --install` once.
  - Run `docker context use bocker` once, or set `DOCKER_HOST=unix://$XDG_RUNTIME_DIR/bocker/docker.sock`.

### Engine API changes

- **Docker:** `POST /containers/create` takes every container setting. `update` changes every resource limit.
- **Bocker:**
  - Create uses the fields that have a `bocker create` flag, and ignores the others. Examples of ignored fields are `BlkioWeight`, `DeviceRequests`, `MemorySwappiness` and `OomKillDisable`.
  - If `Entrypoint` has several words, the first stays the entrypoint. The others go before `Cmd`.
  - `NetworkMode` `default` means `none`.
  - `update` changes memory, CPU and PIDs limits, and the restart policy.
- **Why:** the container settings of Bocker are its CLI flags.
- **To get Docker's behavior:** set other settings with `bocker create` flags, where they exist.

### Engine API streams

- **Docker:**
  - `dockerd` reports events for every object type. It keeps its last 1000 events in memory.
  - It keeps exec instances with the container.
  - It accepts identity tokens in `X-Registry-Auth`.
  - `docker events` prints times in local time.
- **Bocker:**
  - Events come from the event log of the store, so history and `since` work for the events that Bocker records.
  - The log keeps about 2 MiB (two files). It survives restarts, but the log of Docker does not.
  - `bocker events` prints times in UTC.
  - Exec instances are in the memory of the service, and `ExecIDs` stays null.
  - `X-Registry-Auth` works for a username and password. An identity token is ignored, and saved logins apply.
  - On macOS and Windows, a request without a login can't use one that `bocker login` saved in the credential store. The service runs in the VM, which can't reach the store.
  - Health checks record no `exec_*` events.
- **Why:** a health check runs every few seconds, and its events would push all others out of the log. Saved exec sessions are the rest of slice 3 of [`docs/design/engine-api-events.md`](../docs/design/engine-api-events.md). Bocker does not support identity tokens yet.
- **To get Docker's behavior:** read the health of a container with `bocker inspect`. Log in with a password. On Linux, `bocker login` works too.

| Object | Events that Bocker records | Not recorded yet |
| --- | --- | --- |
| Container | create, start, die, kill, stop, restart, pause, unpause, rename, update, destroy, exec_create, exec_start and exec_die | `attach`, `commit`, `exec_detach`, `health_status`, `prune` and others |
| Image | tag, untag, delete, import, load and pull | A build or commit shows only as a `tag` |
| Network | create, connect, disconnect, destroy and prune | None |
| Volume | create, mount, unmount, destroy and prune | None |

### Engine API builds

- **Docker:** `docker build` uses BuildKit (`/session`, `/grpc`) through the buildx plugin when it is installed. The server cannot turn that off.
- **Bocker:** the service has no BuildKit endpoint. BuildKit builds go to the `buildkitd` that `bocker buildkit start` runs and registers as the buildx builder `bocker`. See [BuildKit daemon](#buildkit-daemon).
- **Why:** BuildKit is a gRPC protocol with its own solver. Bocker runs the real BuildKit beside the service, not behind `/grpc`. See [`docs/design/buildkit.md`](../docs/design/buildkit.md).
- **To get Docker's behavior:** run `bocker buildkit start`. Then build with `--builder bocker`, or in the `bocker` Docker context. Without BuildKit, run `DOCKER_BUILDKIT=0 docker build ...` (and `docker builder prune`).

What the classic endpoints do:

- **`POST /build`** is the classic builder endpoint only. The builder of Bocker runs it. It takes `t` (any number, or none), `target`, `labels`, `buildargs`, `dockerfile`, `networkmode`, `nocache` and `q`.
- **The build cache API** is `/build/prune`, and the `BuildCache` list in `/system/df`.
  - `docker system prune` and `system df` use it.
  - `docker builder prune` goes through buildx. It needs `DOCKER_BUILDKIT=0`, as `docker build` does.
- **`RUN --mount=type=secret` and `type=ssh`** get nothing through `/build`. Secrets and SSH agents use the session of BuildKit, which the classic endpoint does not have. A `required` one fails the build, and others are skipped.

### BuildKit daemon

- **Docker:** `dockerd` runs BuildKit inside itself. Builds need no separate daemon or command.
- **Bocker:** BuildKit is a separate rootless `buildkitd`, from the optional `@bocker/buildkit` package. The commands below control it. Docker has no equivalent.
- **Why:** Bocker is daemonless and rootless. BuildKit is a gRPC server that runs for a long time, so it runs as its own process for each user.
- **To get Docker's behavior:**
  1. Run `bocker system service --install` once. Alternatively, run `bocker buildkit start` once for each login session.
  2. Run `docker context use bocker` once, or use `--builder bocker`.

| Command | What it does |
| --- | --- |
| `bocker buildkit start` | Runs `buildkitd` in the background, and registers it as the buildx remote builder `bocker` |
| `bocker buildkit stop` | Stops it |
| `bocker buildkit info` | Reports it |
| `bocker buildkit serve` | Starts `buildkitd` at the first build, and stops it when idle. `bocker system service --install` sets this up with systemd user units. |
| `bocker buildkit serve --forward` | Through the Bocker VM: relays the BuildKit socket on the host to the BuildKit that the guest serves on vsock port 2376. Docker Desktop builds inside its engine. |

- `docker build` uses the builder `bocker` in the Docker context `bocker`, which `bocker system service` creates. It also uses it with `--builder bocker` or `BUILDX_BUILDER=bocker`. The built-in builder of Docker needs none of this.
- Each build sends the whole image to Bocker as an archive (`/images/load`).

### Engine API objects

- **Docker:** `dockerd` does these things:
  - It lists the `bridge` network.
  - It finds the descendants of an image through the local parent chain.
  - It keeps the registry digests of every image that it pulled.
- **Bocker:**
  - **Networks:** `/networks` has no `bridge`. Predefined networks report `Created` as the zero time of Docker. `HostConfig.NetworkMode` defaults to `none`.
  - **`ancestor` filter:** an image counts as built on another when its layers extend the layers of the other.
  - **`RepoDigests`:** lists the digests that a registry gave at `pull` or `push`. If the tag named a list, this is the digest of the list. Images that earlier Bocker releases pulled have none until you pull them again.
  - **`isolation=default` and `is-task=false`** match every container.
- **Why:** rootless Bocker has no bridge, and its store keeps no parent chain.
- **To get Docker's behavior:** use `--network host` or a user-defined network. To record the digest of an image, pull it again.

### Platforms

- **Docker:** runs foreign architectures through emulation, such as QEMU and binfmt.
- **Bocker:** refuses to create a container for a platform that the host cannot run.
- **Why:** no emulation is bundled.
- **To get Docker's behavior:** none. Pull other platforms only to save or push them.

## Users and file ownership

### Container root

- **Docker:** host root, unless user namespaces are configured.
- **Bocker:** always the user that runs Bocker.
- **Why:** rootless user namespace.
- **To get Docker's behavior:** none.

### Non-root container users

- **Docker:** uses the IDs of the image directly.
- **Bocker:** maps the IDs through the `/etc/subuid` and `/etc/subgid` ranges of the user that runs Bocker. This needs `newuidmap` and `newgidmap`.
- **Why:** rootless user namespace.
- **To get Docker's behavior:** add a subordinate range (see the package README).

### Image file ownership

- **Docker:** keeps the owners that the layers store.
- **Bocker:** keeps them too, as far as your subordinate IDs go. Every file belongs to root in these cases:
  - Your computer has no `newuidmap` or no subordinate IDs for you.
  - The owner has a higher number than your range, which usually has 65,536 IDs. An image that you build from it still stores the right owner, but `chown` to such a number fails in a `RUN` step.
  - An older version of Bocker created the container.
- **Why:** rootless user namespace.
- **To get Docker's behavior:** add a subordinate range (see the package README), and create the container again.

### Volume copy-up

- **Docker:** copies files with their owners.
- **Bocker:** copies them with the owners that they have in the container, but not into a volume that is a folder of your computer (`device`). There, the files belong to you.
- **Why:** you could not open or delete files of other users in your own folder.
- **To get Docker's behavior:** use `chown` in a container that has the volume.

## Security defaults

| Feature | Docker | Bocker | Why | To get Docker's behavior |
| --- | --- | --- | --- | --- |
| Capabilities | Starts with a default set of 14 | Starts with 7 of them: `CHOWN`, `DAC_OVERRIDE`, `FOWNER`, `KILL`, `NET_BIND_SERVICE`, `SETGID` and `SETUID` | Least privilege | `--cap-add` for each capability that you need, or `--privileged` |
| `no-new-privileges` | Off by default | On by default | Least privilege | `--security-opt no-new-privileges=false` |

### Ports below 1024

- **Docker:** all container users can listen on them. `--cap-drop NET_BIND_SERVICE` does not change this. With `--network host`, only container root can.
- **Bocker:** all container users can, but not with `--cap-drop NET_BIND_SERVICE`. With `--network host`, no container user can. The Bocker VM is an exception: there, all can.
- **Why:** the host's network does not accept capabilities from the rootless user namespace.
- **To get Docker's behavior:** on Linux, run `sudo sysctl net.ipv4.ip_unprivileged_port_start=80`. This lets all users of the host listen on ports from 80 up.

### Seccomp

- **Docker:** a default profile that is an allowlist.
- **Bocker:** a filter that is a blocklist. It does not accept profile files. It allows all calls except these:
  - Mount, namespace, keyring, BPF and io_uring calls.
  - `ptrace`, `perf_event_open`, `userfaultfd` and `open_by_handle_at`.
- **Why:** there is no profile loader yet.
- **To get Docker's behavior:** `--security-opt seccomp=unconfined` removes the filter.

## Networking and ports

### Default network

- **Docker:** the `bridge` network, with outbound access.
- **Bocker:** an isolated namespace with loopback only, and no outbound access (`none`). There is no `bridge` network.
- **Why:** rootless containers cannot create a host bridge.
- **To get Docker's behavior:** `--network host` for outbound access.

### User-defined networks: outbound access

- **Docker:** members reach the internet through NAT on the bridge, for every protocol. A refused connection fails at connect time.
- **Bocker:** TCP and UDP leave through userspace relays in the network holder. DNS leaves through `127.0.0.11`.
  - **ICMP** does not leave, so `ping` fails.
  - **TCP:** if the destination refuses or cannot be reached, the connection resets. The container already saw it as open. Each relayed connection uses two holder threads, with no limit.
  - **UDP replies** are accepted only from the address that the container sent to. There is no broadcast or multicast.
  - **A closed UDP port** shows as a timeout, not `ECONNREFUSED`.
  - **Idle UDP flows** close after 30 s, or after 120 s when they had an answer. At most 4096 flows are open.
  - **`nft` with `tproxy`** is necessary on the host. Without it, the holder logs "no outbound access", and members stay local.
- **Why:** Bocker is rootless, so it cannot route or masquerade on the host.
  - The holder intercepts traffic with nftables in its own namespace, and opens the connections from the namespace of the host. See [`docs/design/networks-b3.md`](../docs/design/networks-b3.md) and [`networks-b3-udp.md`](../docs/design/networks-b3-udp.md).
  - A relay for `ping` needs a host that allows unprivileged ping sockets (`net.ipv4.ping_group_range`), and many hosts do not. It was deferred, because `ping` is mostly for diagnosis.
- **To get Docker's behavior:** `--network host`, for ICMP or for hosts without `nft`.

### `--internal` networks

- **Docker:** there is no default route through the network. For containers with only internal networks, the embedded DNS does not forward outside names (Docker 26 and later).
- **Bocker:** the same. We assume, but did not confirm, that the SERVFAIL answer for outside names matches that of Docker.

### User-defined networks: shared user namespace

- **Docker:** each container has its own user namespace only with userns-remap, and none by default.
- **Bocker:** every container on a user-defined network runs in one user namespace for each store. A helper process, the network holder, owns it.
  - The ID mapping of the holder is fixed when it starts. The holder stops 60 seconds after the last networked container. Only then does a change to `/etc/subuid` or `/etc/subgid` apply.
  - Without `newuidmap` and `newgidmap`, only container root is mapped. A networked container with another user is refused at start.
  - `exec --privileged` is refused in such a container, because the command could reach the other members. So are a privileged container, and one with `CAP_SYS_ADMIN` or `CAP_NET_ADMIN`.
- **Why:** a rootless process can join a network namespace only with the user namespace that owns it.
- **To get Docker's behavior:** install the `uidmap` package for non-root container users.

### User-defined networks: addresses

- **Docker:** a new IP address and MAC address at each start, unless you give `--ip` or `--mac-address`.
- **Bocker:** the addresses that the container gets when it joins the network. It keeps them across restarts.
- **Why:** this is simpler, and nothing relies on Docker's reallocation.
- **To get Docker's behavior:** use `network disconnect` and `connect` to get a new address.

### `--add-host NAME:host-gateway`

- **Docker:** the gateway of the default bridge, or the `host-gateway-ip` of the daemon.
- **Bocker:** the address of the host on its default route, or `BOCKER_HOST_GATEWAY_IP`. Bocker finds it at each start. From a user-defined network, containers reach it through the outbound relays.
- **Why:** there is no `docker0` bridge on the host.
- **To get Docker's behavior:** `BOCKER_HOST_GATEWAY_IP=IP`.

### DNS options without a user-defined network

This entry is about `--dns`, `--dns-search` and `--dns-option`.

- **Docker:** a generated `resolv.conf` for every container.
- **Bocker:** an isolated or host-network container gets a generated `resolv.conf` only when you give one of these options. The nameservers, search domains and options of the host fill in what you do not give.
- **Why:** the isolated containers of Bocker have no network to resolve through. A resolver file matters only when you ask for it.

What the container gets in the other cases:

| Container | `resolv.conf` with none of the options | `hosts` with `--add-host` alone |
| --- | --- | --- |
| Isolated | The file of the image | A localhost file with its entries |
| Host network | The file of the host | The `/etc/hosts` of the host with its entries |

### Embedded resolver

- **Docker:** answers names on the networks of the container at `127.0.0.11`, and forwards the others through the daemon.
- **Bocker:** the same, but from the network holder.
  - It answers names, aliases and short IDs, with A, AAAA (empty) and PTR.
  - It forwards other names to the `--dns` servers of the container. If there are none, it uses the IPv4 resolvers of the host, as read when the holder starts.
  - On a user-defined network, IPv6 `--dns` servers are written nowhere, and get no queries. With only IPv6 servers, outside names get SERVFAIL.
- **Why:** Bocker follows the documented behavior of Docker. The holder reads `/etc/resolv.conf` once.
- **To get Docker's behavior:** after you change the resolvers of the host, restart the networked containers.

### Privileged containers on user-defined networks

- **Docker:** allowed.
- **Bocker:** `create`, `run`, `network connect` and Compose refuse a container on a user-defined network if it has one of these options:
  - `--privileged`.
  - `--cap-add SYS_ADMIN`, `--cap-add NET_ADMIN` or `--cap-add ALL`.
- **Why:** members of a user-defined network share one user namespace. Those capabilities give a container power over the bridges, and over the endpoints of the other members.
- **To get Docker's behavior:** use `--network none` or `--network host` for such a container. In Compose, services join `<project>_default` unless they set `network_mode`. Thus a `privileged` service needs `network_mode: none` or `host`.

### `/etc/hosts` on user-defined networks

- **Docker:** lists the hostname of the container on its primary address.
- **Bocker:** lists the hostname on each of its addresses, primary first.
- **Why:** harmless and simpler.
- **To get Docker's behavior:** not necessary.

### Network drivers and options

- **Docker:** `bridge`, `overlay`, `macvlan`, `ipvlan` and plugins, with `-o` driver options and IPv6.
- **Bocker:** only `bridge`. It rejects `-o`, other drivers and IPv6 subnets.
- **Why:** rootless networking cannot supply them.
- **To get Docker's behavior:** none.

### Connecting `none` containers

- **Docker:** refuses to connect a container on `none` to another network.
- **Bocker:** allowed. The container keeps `none` as its mode, and joins the network at its next start.
- **Why:** kept from the first networks slice.
- **To get Docker's behavior:** create the container again with `--network`.

### Compose default network

- **Docker:** `<project>_default`, with outbound access.
- **Bocker:** `<project>_default`, with outbound TCP and UDP only, as for any user-defined network.
- **Why:** the same as for [outbound access](#user-defined-networks-outbound-access).
- **To get Docker's behavior:** `network_mode: host` on a service.

### Listen address of published ports

Docker listens on all interfaces, but Bocker listens on loopback by default.

| Option | Docker | Bocker |
| --- | --- | --- |
| `-p` without an IP | All interfaces, `0.0.0.0` and `[::]` | `127.0.0.1`, or `BOCKER_PUBLISH_ADDRESS` |
| `-P` / `--publish-all` | All interfaces | `127.0.0.1`, or `BOCKER_PUBLISH_ADDRESS` |
| Compose `ports` without an IP | All interfaces | `127.0.0.1`, or `BOCKER_PUBLISH_ADDRESS` |

- **Why:** this keeps services off the network unless you ask. Images often expose services that were never meant to face a network.
- **To get Docker's behavior:** set `BOCKER_PUBLISH_ADDRESS=0.0.0.0` (or `::`). For `-p` and Compose `ports`, you can also write the IP in the value.

### Published address timing

- **Docker:** a daemon setting, which applies when the container starts.
- **Bocker:** reads `BOCKER_PUBLISH_ADDRESS` when you create the container, and stores it with the container.
- **Why:** the rules are saved in the container record.
- **To get Docker's behavior:** after you change the variable, create the container again.

### Port forwarding

- **Docker:** iptables rules, which bypass host firewalls such as ufw.
- **Bocker:** a userland relay process listens on the host port. Thus the rules of the host firewall still apply.
- **Why:** rootless containers cannot change iptables.
- **To get Docker's behavior:** none.

### SCTP

- **Docker:** supported for `-p` and `-P`.
- **Bocker:** `-p` rejects it, and `-P` skips it.
- **Why:** the relay does not implement it.
- **To get Docker's behavior:** none.

### Published ports on macOS

- **Docker:** Docker Desktop opens each published port on the Mac when the container starts. It uses the published-port rules that its engine knows.
- **Bocker:** a forwarder runs beside the vfkit VM.
  - Every half second, it asks the guest which TCP and UDP ports listen on loopback or on every address. It listens on the same address and port on the Mac.
  - It forwards everything that listens there, not only container ports.
  - A port appears up to half a second after the container starts.
  - Each UDP client address gets its own flow to the guest. The flow closes after 90 idle seconds, as in the userland proxy of Docker.
  - Under WSL, the `localhost` forwarding of WSL itself applies.
- **Why:** the agent can read the list of listening sockets in the guest without the engine. The list also includes the containers of the Engine API.
- **To get Docker's behavior:** none.

### Relay limits

- **Docker:** no fixed limit for each port.
- **Bocker:** at most 128 concurrent TCP connections and 128 UDP flows for each published port. UDP flows close after 90 idle seconds, as in the userland proxy of Docker.
- **Why:** this limits the threads of the relay.
- **To get Docker's behavior:** none.

## Volumes and mounts

### `z` and `Z` options

- **Docker:** relabel for SELinux.
- **Bocker:** accepted and ignored.
- **Why:** relabeling has no effect in a rootless user namespace.
- **To get Docker's behavior:** none.

### Volume drivers

- **Docker:** plugins, and `local` driver options such as NFS or tmpfs through `-o`.
- **Bocker:** only `local`, and only its options for host folders: `type=none`, `o=bind` and an absolute `device`. Other types, keys and drivers are rejected.
  - For a host-folder volume, the mount `Source` of a container is the folder.
  - Docker shows the `_data` of the volume, and bind-mounts the folder onto it.
- **Why:** a rootless runtime cannot mount the other sources. With no daemon, nothing mounts the folder onto `_data`, so containers bind the folder directly.
- **To get Docker's behavior:** for storage in memory, use `--tmpfs` or `--mount type=tmpfs`.

### `--mount` keys

- **Docker:** also has `bind-propagation`, `bind-recursive=writable` and `readonly`, `volume-driver`, `volume-opt`, `volume-subpath` and others.
- **Bocker:**
  - `volume-driver` takes only `local`, and `volume-opt` takes only the options for host folders. See [Volume drivers](#volume-drivers).
  - `bind-recursive` takes only `enabled` and `disabled`.
  - `bind-propagation`, `volume-subpath` and other keys fail with "unexpected key".
- **Why:** not implemented.
- **To get Docker's behavior:** none.

### `--device`

- **Docker:** makes a device node for the container, and limits what it may do with the device to the letters `r`, `w` and `m`.
- **Bocker:** binds the device of the host, and the container can do with it what you can do.
  - `rw` and `rwm` are the same, because nobody can make device nodes without root. Fewer letters are refused.
  - The device keeps its owner, so it shows `nobody` unless it is yours. Access that you have only through a group of the host, such as `render`, can be missing in the container.
  - CDI names, such as `vendor.com/class=name`, are refused.
- **Why:** device nodes, and the cgroup rules for them, need root.
- **To get Docker's behavior:** to limit access, change the permissions of the device on the host.

### Compose volume with changed `driver_opts`

- **Docker:** `compose up` asks whether to create the volume again, which loses the data. `-y` accepts.
- **Bocker:** `compose up` refuses, with "volume NAME exists with other driver options; remove it (bocker compose down --volumes, or bocker volume rm NAME) to create it from the Compose file".
- **Why:** a new volume loses the data. Bocker does not ask, so `-y` changes nothing here.
- **To get Docker's behavior:** run `bocker compose down --volumes` (or `bocker volume rm NAME`), then `up`. This deletes the data.

### `compose down --volumes`

- **Docker:** removes the volumes of the project.
- **Bocker:** removes the volumes of the project that no remaining container uses.
- **Why:** Bocker does not remove a volume that another container uses.
- **To get Docker's behavior:** remove the other container first.

### Compose builds

- **Docker:** builds with BuildKit, several services at the same time. It adds the labels `com.docker.compose.project`, `com.docker.compose.service` and `com.docker.compose.version` to an image. `build.network` is the network of the computer if it is not set. A build secret from a variable that is not set is missing in the step.
- **Bocker:** builds one service after the other, and adds only the labels of the file. The steps have no network, unless `build.network` is `host`. `compose build` stops if the variable of a secret is not set.
- **Why:** Bocker has its own builder, and its steps have no network by default. An error shows the missing variable before the build starts.
- **To get Docker's behavior:** set `network: host`.

### Compose secrets and configs

- **Docker:** gives a secret or config from `environment` or `content` its `uid` and `gid`. It refuses them in a service with `read_only: true`. It ignores `uid`, `gid` and `mode` for a `file` without a message.
- **Bocker:** the file belongs to root in the container, with a warning about another `uid` or `gid`. They also work with `read_only: true`. Bocker warns that a `file` keeps its owner and mode.
- **Why:** files of a container belong to one user without root. Bocker writes the files before it starts the container, so a read-only root does not prevent it.
- **To get Docker's behavior:** a `mode` of 0444, which is the default, lets each user read the file.

## Container lifecycle and output

### Restart after reboot

- **Docker:** the daemon restarts `always` and `unless-stopped` containers.
- **Bocker:** nothing restarts containers after a reboot. `unless-stopped` behaves like `always`.
- **Why:** there is no daemon.
- **To get Docker's behavior:** start containers from a user service manager.

### Supervision scope

- **Docker:** every container.
- **Bocker:** restart policies and health checks run only for detached and TTY runs, under the monitor.
- **Why:** foreground runs without a TTY have no monitor.
- **To get Docker's behavior:** run with `-d`.

### Shared namespaces and cgroups

This entry is about `--pid`, `--ipc`, `--userns`, `--cgroup-parent` and `--oom-score-adj`.

- **Docker:** any container can join any other, and root in the container is root of the host with `--userns host`.
- **Bocker:** root in the container is always you.
  - A container on a user-defined network joins only others on such networks, and a container without one joins only others without one.
  - `--pid host` shows all processes of the host, but reaches only yours.
  - `--cgroup-parent` starts at the cgroup that Bocker runs in, and must be one that you can write to.
  - `--oom-score-adj` cannot go below the score of Bocker itself.
- **Why:** the kernel allows more only to root. A process joins a namespace only with the user namespace that owns it.
- **To get Docker's behavior:** none without root. Put both containers on user-defined networks to let them join.

### The end of a foreground client

- **Docker:** the container runs on when the client is killed or nobody reads its output, and the daemon saves the output.
- **Bocker:** the container runs on, but without a TTY it finds its output closed, and nothing more is saved. Many programs then end.
- **Why:** there is no daemon, so the client saves the output.
- **To get Docker's behavior:** run with `-d`, and follow with `logs -f`.

### Log drivers

- **Docker:** has drivers that send the output elsewhere, such as `syslog` and `journald`. `json-file` and `local` have their own file formats, and `local` compresses older files.
- **Bocker:** has `json-file`, `local` and `none`. All use the format of Bocker, without compression. Of the log options, it has `max-size`, `max-file` and `compress`, and refuses the others.
  - Wrong log options fail when the container is made. Docker finds some of them at the start, and leaves a container behind.
  - With `none`, up to 2 MB of the output of a detached or TTY run goes through files in the private store, so that `attach` can show it. Bocker removes them at the end of the run.
- **Why:** there is no daemon that could pass the output on.
- **To get Docker's behavior:** `bocker logs -f NAME | logger` sends the output to syslog.

### `logs -f --until`

- **Docker:** ends at the first line after the time, so it waits for as long as the container is silent.
- **Bocker:** ends at the time.
- **Why:** it is what the option says, and `events --until` does the same.
- **To get Docker's behavior:** none.

### `inspect` layout

- **Docker:** fills every field of the layout, and `--type` also takes `plugin` and the Swarm types.
- **Bocker:** uses the same layout, with these differences:
  - `--type` takes `container`, `image`, `network` and `volume`.
  - `LogPath`, `ResolvConfPath` and `HostsPath` are empty.
  - `--mount` entries are only in `Mounts`, not in `HostConfig.Mounts`. `Mounts` has no `Mode`, `Driver` or `Propagation`.
  - `PortBindings` shows the listen address that Bocker chose, and the ports of `-P`. `NetworkSettings.Ports` leaves out ports that are not published.
  - `Hostname` is the name of the container, unless `--hostname` sets it. In Docker it is the start of the ID.
  - Containers from an earlier Bocker do not show options such as `Binds` and `CapAdd`.
  - In a template, an unknown field below the top level prints `<no value>`. In Docker it is an error. An empty list or map that Docker shows as `null` is `[]` or `{}`.
  - A template that prints a whole object, such as `{{.State}}`, shows `map[Status:running …]` with the names of the fields. Docker shows only the values: `{running …}`.
- **Why:** Bocker reports only what its store records.
- **To get Docker's behavior:** none.

### `--init`

- **Docker:** runs tini as `/sbin/docker-init`. `init: true` does the same in Compose.
- **Bocker:** runs its own binary there. Its messages start with `docker-init:`. This also applies to `init: true` in Compose.
  - It refuses `--init` if the container has a mount at `/sbin/docker-init`.
  - `HostConfig.Init` is `null` after `--init=false`.
- **Why:** the static binary of Bocker is already on every host, so it needs no other package.
- **To get Docker's behavior:** set `BOCKER_INIT_BINARY_PATH` to a static tini.

### `version` and `info`

- **Docker:** also shows the Go version, commit, build date, context, CLI plugins, containerd and runc.
- **Bocker:** leaves these out. If the Bocker in the VM is older than this change, `version` shows its version as the client too.
- **Why:** Bocker has no such parts, or does not record them.
- **To get Docker's behavior:** none.

### `system df` and `system prune`

- **Docker:** shows an unknown filter in the prompt first. Its reclaimable size can be wrong when images share layers.
- **Bocker:**
  - `system df` counts the layers that only unused images have as reclaimable.
  - `system prune` refuses an unknown filter with exit status 1, before it removes something.
  - `label=` keeps all build cache, because caches have no labels.
  - The total is `unknown` if the image of a removed container is gone. It can be larger than the size in `system df`, because it counts the stored files.
  - The cache of `bocker buildkit` stays.
- **Why:** these are safer, or follow from how Bocker stores data.
- **To get Docker's behavior:** use `buildctl prune` for the cache of BuildKit.

### `ps`

| | Docker | Bocker |
| --- | --- | --- |
| Columns | CONTAINER ID, IMAGE, COMMAND, CREATED, STATUS, PORTS and NAMES | The same, with the same status wording |
| `--format` | Also `raw`, and `psFormat` in the Docker config | `table`, `json` and templates. `.Platform` and `.HealthStatus` are not available |
| `.CreatedAt` | Local time | UTC |
| `.Networks` without a user-defined network | `bridge` | `none` or `host` |
| Bad `--filter` syntax | Exit status 125 | Exit status 1 |
| A container that waits to restart | `Restarting` | `Exited` |
| PORTS | Also lists exposed ports that are not published | Only published ports |

- **Why:** exposed ports are not kept with the container. The restart backoff is in the monitor.
- **To get Docker's behavior:** none.

### `top`

- **Docker:** runs the `ps` of the host with your options, and picks the processes of the container by their `PID` column. Without that column, as with `-o user`, it gives an error.
- **Bocker:** reads the processes itself.
  - It takes the usual options of `ps`, and refuses the others, such as `-C`, `-u`, `-L` and the formats `s`, `v` and `X`.
  - The `PID` column is optional.
  - `f` shows a tree of the container only.
- **Why:** the host, or the Bocker VM, may have no `ps`, or one with other options.
- **To get Docker's behavior:** run `ps` itself with the process IDs from `bocker top NAME -o pid`.

### `compose` variables and conditions

- **Docker:**
  - `depends_on` accepts `restart: true`.
  - An unquoted YAML number in `environment` is changed to decimal (`010` becomes `8`).
  - `compose config` prints `x-` fields. An `environment` name that starts with `x-` becomes a variable with the name `#extensions`.
- **Bocker:**
  - `restart: true` gives an error.
  - An unquoted number keeps its text (`010`). `1e3` becomes `1000.0`.
  - `compose config` omits `x-` fields. An `environment` name that starts with `x-` stays the same.
  - `up` stops with an error if a dependency restarts for 90 seconds and does not become ready.
- **Why:** Bocker does not restart services together. The limit prevents an endless wait.
- **To get Docker's behavior:** put quotes around numbers.

### Several Compose files

- **Docker:** `-f -` reads a file from standard input. `COMPOSE_ENV_FILES` names variable files. `include` and `extends` also take files from Git and OCI registries.
- **Bocker:** does not support these. If `-f` is before and after the subcommand, Bocker uses only the files after it.
- **Why:** they are not implemented. The option parser causes the `-f` difference.
- **To get Docker's behavior:** write the settings to a file, use `--env-file`, and put all `-f` options before the subcommand.

### `compose` output options

- **Docker:** `--progress json` prints each step as JSON, and `--progress tty` draws over the earlier lines. `--parallel` limits how many services Docker works on at the same time. `--ansi` accepts any value.
- **Bocker:** refuses `--progress json`. `auto`, `tty` and `plain` print a line for each result. `--parallel` makes no difference, because Bocker works on one service after the other. `--ansi` accepts `never`, `always` and `auto`, and colors only `logs`. `--dry-run` prints only the results, and `compose config` lists no models.
- **Why:** Bocker has no live display of its progress.
- **To get Docker's behavior:** none.

### `compose up`, `run`, `exec`, `stop` and `restart`

- **Docker:**
  - `up` has a menu with keys, colors and `--no-deps`.
  - `restart` has a `--no-deps` option.
  - `stop` and `restart` use only the services of the active profiles.
- **Bocker:**
  - `up` has no menu, colors or those options. It builds and pulls all images before it starts a container.
  - The option `restart --no-deps` gives an error.
  - `stop` and `restart` use the services of all profiles, as `down` does.
  - `exec -d` returns after the command starts, and gives exit status 1 if it cannot start.
- **Why:** the other options are not implemented.
- **To get Docker's behavior:** name the services for `stop` and `restart`.

### `compose watch`

- **Docker:** the system tells it about changes. It deletes files with `rm`, as the user of the container. A change of `develop` replaces the container at the next `up`. With `--abort-on-container-exit`, a restart by `up --watch` ends the `up`.
- **Bocker:**
  - It compares the times, sizes and modes of the files again and again. A change that keeps all of them is not seen. In very large folders it looks less often.
  - It copies and deletes as root of the container, so it can also delete what the user of the container can't. It can't copy into a `tmpfs` or a read-only mount.
  - A change of `develop` replaces no container, and a restart by `up --watch` does not end the `up`.
  - A missing `develop` or `build` is an error before the containers start. `--dry-run` shows the start, and does not watch.
- **Why:** macOS and Windows don't tell the VM about changes of their files. An image does not need a shell or `rm`.
- **To get Docker's behavior:** put large folders that the service does not need into `ignore`.

### `compose cp` and `push`

- **Docker:** `cp --all - SERVICE:PATH` fills one of several containers, and then fails. `push` uses plain HTTP for a registry on this computer.
- **Bocker:** `cp --all - SERVICE:PATH` fails before it copies, if there are several containers. `push` needs `--insecure-registry` for plain HTTP, as `bocker push` does.
- **Why:** the input can be read only once. Bocker uses plain HTTP only if you ask for it.

## Images, builds and registries

### Build layers

- **Docker:** one layer for each instruction that changes the filesystem, with BuildKit caching.
- **Bocker:** one flattened layer. History records each step with zero bytes. `COPY --link` is accepted, and makes no difference.
  - The builder has its own cache of steps. `--cache-from` and `--cache-to` are not available.
  - `COPY --from` runs again when any file of the source stage changed, not only the copied ones.
- **Why:** the image stays simple, and the cache is separate from it.
- **To get Docker's behavior:** none.

### Sizes in `images`

- **Docker:** DISK USAGE is the compressed content and the unpacked files together. CONTENT SIZE is the compressed content.
- **Bocker:** DISK USAGE is the unpacked files alone, as in SIZE and `system df`. CONTENT SIZE is the files of the image in the store: its layers, as they were pulled or built, and its config.
  - For an image that Bocker built, CONTENT SIZE can be larger than DISK USAGE, because its layer is not compressed.
- **Why:** Bocker stores the compressed layers only. Each container unpacks its own copy.
- **To get Docker's behavior:** add the two numbers.

### IDs of images with several platforms

- **Docker:** the ID of an image is the digest of its index, which names all platforms. In `images --tree`, each platform has the digest of its manifest.
- **Bocker:** the ID of an image is the digest of the configuration for this computer's platform, as for every other image. In `images --tree`, each platform has the digest of its manifest, as in Docker. An image with one platform and no index shows its ID there. Commands also find an image by the digest of its index or of one manifest.
- **Why:** older stores and older versions of Bocker use this ID, and containers keep it.
- **To get Docker's behavior:** none. `images --digests` shows the digest of the index after a pull or push.

### `COPY` and `ADD`

- **Docker:**
  - `--chmod` sets exactly the given mode on folders too. With `--chmod=644`, only root can enter them.
  - Several files can go to one destination file. The last one wins.
  - A variable in `--exclude` stays as it is, and a variable in `--from` is an error.
- **Bocker:**
  - `--chmod` gives a folder the search permission (`x`) for each class that can read it, and its owner all permissions. Thus `--chmod=644` gives files `644` and folders `755`.
  - Several files need a destination folder, which ends with `/` or exists. If not, the build fails.
  - Variables in `--exclude` and `--from` get their value.
- **Why:** the build runs without root, so a folder without `x` closes itself to the build. The other two find or avoid mistakes.
- **To get Docker's behavior:** use `RUN chmod` for the exact mode of a folder.

### `build -q` and a context from stdin

- **Docker:** `-q` shows no output of a step, also if it fails. An archive from stdin can use gzip, bzip2 or xz.
- **Bocker:** `-q` shows the output of a step that fails. An archive can use gzip or zstd. Others give an error.
- **Why:** the output says why the build failed. Bocker has no bzip2 and xz decoder, also for `ADD`.
- **To get Docker's behavior:** `xz -dc context.tar.xz | bocker build -`.

### `rmi`

- **Docker:** prints `Untagged:` and `Deleted:` lines. `--no-prune` keeps untagged parents. `-f TAG` removes the last tag of an image that a running container uses, and keeps the image without a tag. `--platform` removes a platform that a running container uses, and keeps the names of an image that has no platform left.
- **Bocker:** prints nothing when it removes an image. `--platform` refuses a platform that a running container uses, and the last platform takes the names with it. `--no-prune` is not available. `-f TAG` refuses the last tag of an image that a running container uses.
- **Why:** images have no parent images in the store. The container needs its image for `diff` and `commit`. A name in the store always stands for an image.
- **To get Docker's behavior:** stop the container first.

### `RUN --mount` in the classic builder

- **Docker:** `DOCKER_BUILDKIT=0` builds refuse `RUN --mount` and `--network`. BuildKit builds take them.
- **Bocker:** every build takes them, including `bocker build --secret` and `--ssh`.
- **Why:** one builder serves both.
- **To get Docker's behavior:** not necessary.

### Cache mounts

- **Docker:** `RUN --mount=type=cache,uid=U,gid=G` creates the cache with owner U:G. `builder prune` without `--all` keeps some cache records.
- **Bocker:**
  - `uid` and `gid` need subordinate IDs. Without them, the cache belongs to root.
  - Caches are in `BOCKER_HOME/build-cache`.
  - `builder prune` removes every unused cache, with or without `--all`, and every cached step. Its filters are `until` (last use) and `id`.
  - `/build/prune` refuses space limits.
- **Why:** a rootless build cannot give files to other IDs on the host without subordinate ID mapping. Images do not need the cache after the build.
- **To get Docker's behavior:** add a subordinate range (see the package README).

### `login` and `logout`

- **Docker:** write to the config or credential helper of Docker.
- **Bocker:** write to the credential store of the system, in entries of Bocker. Without a store, write to a file of Bocker, with a warning. The helpers and plaintext entries of Docker are read, but not written.
- **Why:** this avoids a change to the credentials of another tool.
- **To get Docker's behavior:** log in with `docker login`, to share credentials with both.

### `search`

- **Docker:** uses the v1 search API of the registry.
- **Bocker:** when v1 search is missing, uses the repository catalog of the registry. Those results have no description or stars.
- **Why:** search then works against Bocker Registry and other registries.
- **To get Docker's behavior:** not necessary.

### `manifest push`

- **Docker:** copies entries from other repositories. It mounts their blobs.
- **Bocker:** refuses lists with entries from other repositories.
- **Why:** cross-repository mounts are not implemented.
- **To get Docker's behavior:** first push all entries to the repository of the list.

## Bocker-only additions

Docker does not have these, so they cannot conflict. Scripts written for Docker do not use them.

- **`workspace`.**
- **`machine`.** Docker Desktop manages its VM from its app. These variables apply:
  - `BOCKER_MACHINE_DRIVER`, `BOCKER_MACHINE_START_TIMEOUT` and `BOCKER_MACHINE_STOP_TIMEOUT`.
  - `BOCKER_VM_IMAGE_SOURCE_TYPE`, `BOCKER_VM_IMAGE_URL` and `BOCKER_VM_IMAGE_SHA256`.
  - `BOCKER_VFKIT_PATH` and `BOCKER_WSL_PATH`.
- **`ui`,** the browser interface. Docker has it in Docker Desktop, not in its CLI.
- **`registry serve`, `registry https` and `registry gc`,** with the dashboard.
- **Other variables:** `BOCKER_HOME`, `BOCKER_INIT_BINARY_PATH`, `BOCKER_PUBLISH_ADDRESS`, `BOCKER_REGISTRY_PORT`, `BOCKER_SUBUID_PATH`, `BOCKER_SUBGID_PATH`, `BOCKER_UI_PORT` and `BOCKER_UI_TERMINAL_PATH`.

## Keeping this file current

1. Add, change or remove an entry in the same change that introduces, alters or removes a deviation.
2. Check the entry against the code.
3. Write it with the four parts at the top of this file. If each part is only a few words, use a table row.
4. Note it in the PR as a decision for review.

If a deviation becomes a missing feature, or the reverse, move it between this file and the parity table.
