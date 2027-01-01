# Design note: shared networks and name resolution (slice B2)

Status: built. The three decisions at the end were accepted as recommended. B2a to B2d are done (see "B2b to B2d as built"). The approach has not run on youki itself: verification step 1 below is a user to-do, because no Linux machine is available yet. Slice B1 (network commands, stored configuration, address management, Compose project networks) is merged into this branch. This note covers how containers on a user-defined network reach each other and resolve each other's names, without root and without a daemon.

## Goal

Containers on the same user-defined network, including Compose services, can:

- connect to each other's addresses, using the IPs B1 already assigns;
- resolve each other by container name, network alias, Compose service name and short ID, through a resolver at `127.0.0.11`, as in Docker.

Containers on different networks stay unable to reach each other. A container on several networks reaches the members of each.

Out of scope: outbound access from user-defined networks (which makes `--internal` meaningful), built in slice B3 (see [`networks-b3.md`](networks-b3.md)), the default `bridge` network, and IPv6.

## Constraints

- Rootless only: no root, no setuid helper beyond the existing optional `newuidmap`/`newgidmap`, and no changes to the host's network.
- No daemon. A helper process may live while it has work, but nothing may need to run at boot.
- The bundled youki runs containers. It currently runs `run` with one new user namespace per container.
- The relay that publishes ports already joins a container through `pidfd_open`, then `setns` into its user namespace and then its network namespace. Its listening sockets stay in the host namespace because they're opened before the `setns`.

## What the spike established

These were run on the Cloud host as the unprivileged `tester` user with `unshare`, `nsenter` and iproute2:

1. An unprivileged user can create a user and network namespace (`unshare -Urn`), and inside it create a bridge, veth pairs and addresses, and move a veth end into a second network namespace owned by the same user namespace. TCP between the two works.
2. **A process can't join a network namespace owned by another user namespace unless it joins that user namespace too.**
   - Joining from the host user namespace fails with EPERM, because joining needs CAP_SYS_ADMIN in the caller's own user namespace.
   - Creating a sibling user namespace first fails with EACCES on `/proc/PID/ns/net`.
   - Joining the owning user namespace, then the network namespace, works.
3. A process that is root in the shared user namespace can:
   - create a network namespace;
   - keep it alive with only an open file descriptor;
   - bind UDP port 53 on `127.0.0.11` inside it;
   - return to its own namespace and keep serving that socket.

   Another process can join the namespace through `/proc/<pid>/fd/<n>`.

Finding 2 rules out keeping a separate user namespace per container on a shared network. Every container on a user-defined network must share one user namespace. This is the model rootless Podman uses.

## Architecture

### Network holder

`bocker internal network-holder` is a per-store helper process. A Bocker command starts it on demand, detached and in its own session. While running, it owns these:

- **U**: a user namespace mapping container root to the invoking user. When subordinate ranges exist, it maps the whole `/etc/subuid` and `/etc/subgid` range through `newuidmap`/`newgidmap`, so container users keep working.
- **N0**: the holder's network namespace, owned by U. It contains one bridge per active Bocker network, named `bk-<first 12 hex digits of the network ID>` (15 characters), with the network's gateway address. IP forwarding in N0 is off, so traffic can't pass between bridges.
- **Endpoint namespaces**: one per running container on a user-defined network, owned by U. The holder creates each one in a short-lived thread, keeps it by file descriptor, and adds one veth per network the container is on. The container end is named `eth0`, `eth1`, and so on in the container's network order. The holder also sets the address B1 stored, brings up `lo`, and adds a default route through the primary network's gateway.
- **Resolver sockets**: UDP and TCP on `127.0.0.11:53` inside each endpoint namespace, served by one event loop in the holder.
- **Upstream socket**: opened in the host network namespace before the holder unshares, used to forward names it doesn't know.

The holder takes no store lock, because the store lock is not reentrant (see WISDOM). Clients send everything it needs in each request.

Control is a Unix socket at `<store>/network/holder.sock`, inside the private store directory. Requests are JSON lines:

- `attach {container, endpoints[]} -> {netns_path, userns_path}`
- `started {container, pid}`
- `detach {container}`
- `connect` and `disconnect`, for hot-plugging
- `status`

The holder takes an exclusive lock on `<store>/network/holder.lock` for its whole life, so only one runs per store. A client that can't connect takes that lock, starts a holder and retries.

### Container start

For a container whose record has user-defined `networks` (B1), each start does the following. This covers `start`, `run`, a restart by the monitor, and `compose up`.

1. Ensure the holder is running and send `attach`. The holder creates the endpoint namespace, veths and resolver sockets.
2. Rewrite `config.json` before calling the runtime.
   - Set `user` to the namespace path `/proc/<holder>/ns/user`, with no ID mappings of its own.
   - Set `network` to the returned `/proc/<holder>/fd/<n>`.
   - Bind-mount a generated `resolv.conf` and `hosts` from the bundle:
     - `resolv.conf` holds `nameserver 127.0.0.11` and `options ndots:0`.
     - `hosts` holds localhost plus the container's own name and addresses.

   The paths change with every holder, so they're written at start, not at create.
3. Run the runtime as today. After it starts, send `started` with the workload's PID. The holder keeps a pidfd and detaches the endpoint by itself when the workload exits. That covers crashes, foreground runs and `kill -9` without depending on the monitor. The monitor and CLI also send `detach` as the fast path.

Containers with `--network none` or `host`, and those created before B2, keep their own user namespace, exactly as today.

### Connect and disconnect

On a stopped container, `network connect` and `disconnect` only change the record, as in B1. On a running container, they also ask the holder to add or remove a veth in its endpoint namespace and to update the resolver. That is Docker's hot-plug behaviour.

### Resolver

The resolver knows which container a query comes from by the endpoint namespace its socket lives in. It answers from the networks that container is on.

- **Names:** container name, network-scoped aliases (which include Compose service names, as B1 already stores), and the 12-digit short ID, matched case-insensitively. Only running members are answered. A name shared by several members returns every address, which gives Docker's round-robin.
- **Record types:**
  - A queries get the member addresses.
  - AAAA queries for a known name get an empty answer.
  - PTR queries resolve member addresses back to names.
  - The TTL is 600 seconds, as in Docker.
- **Unknown names:** forwarded raw to the host's upstream resolvers through the host-namespace socket. The upstreams are read from the host's `/etc/resolv.conf` when the holder starts.

The parser is a small hand-written one: a single question, with A, AAAA and PTR answers. That avoids a large DNS dependency, and it gets unit tests for every message shape.

### Ports

The relay already joins a container's user namespace and then its network namespace. Because the holder starts with the invoking user as the owner of U, the relay joins U and the endpoint namespace the same way. `-p` keeps working unchanged.

### Lifetime

The holder exits 60 seconds after its last endpoint detaches. It first removes its socket while holding the lock, so a client can't attach to a holder that is about to exit. N0 and the bridges disappear with it. Endpoint namespaces live only while their container runs.

The holder must outlive every member: if it dies, N0 goes away, the veth pairs with it, and members lose connectivity. A client that finds the holder gone while members still run, for example after `kill -9`, starts a new one and re-attaches the running members from their records. A running workload's namespace still exists, so the new holder can rebuild its veth in place.

### Netlink

Bridges, veths, addresses and routes are created over rtnetlink from Rust. The candidates are the `netlink-packet-route` and `netlink-sys` crates, used synchronously. `ip` is not on every host; it was missing here until installed. Check each new crate against the locked `rust-version` test. If they don't fit, hand-written rtnetlink messages are about 300 lines.

## Consequences and new deviations

Each of these goes into `meta/DOCKER_DEVIATION.md` with the slice:

- **Shared user namespace.** Containers on user-defined networks share one user namespace. For containers with no added capabilities, the default, this changes nothing visible. A container given `--privileged` or `CAP_SYS_ADMIN`/`CAP_NET_ADMIN` would have power over the shared namespace, including the bridges and other members' endpoints. Decision needed, see below.
- **Changing subordinate ranges.** The ID mapping is fixed when the holder starts. A change to `/etc/subuid` takes effect after the holder's next start, which happens once no networked container is running.
- **Stable addresses.** B1 gives each member a stable address. Docker allocates a new dynamic address at each start unless `--ip` is used. Keeping B1's behaviour is simpler and doesn't break anything that relies on Docker's.
- **Still no outbound access**, the same deviation B1 recorded, until B3 (see [`networks-b3.md`](networks-b3.md)).

These B1 deviations are removed: "members are isolated with no DNS", and "Compose service DNS unavailable".

## Alternatives considered

- **A user namespace per container, joining a network namespace by path.** This keeps today's per-container ID mapping, but the spike showed the kernel refuses it (finding 2).
- **Running the runtime inside U, Podman's re-exec model.** Bocker would enter U itself and run youki as root there, with no user namespace in the spec. This works independently of youki's support for joining a user namespace by path, so it's the fallback if verification step 1 below fails. It changes how every networked runtime call is made, and youki may then treat itself as root for cgroups.
- **`/etc/hosts` only.** Writing member names into each container's hosts file at start is simple, but goes stale when members start, stop or change address, and can't do round-robin.
- **Resolver on the gateway address (Podman's aardvark-dns model).** It works, but it needs the source address to identify the querying container, and it differs from Docker's `127.0.0.11`. Finding 3 makes Docker's address cheap.
- **iptables or nftables.** Nothing in B2 needs packet rewriting. B3 may use nftables inside N0 for NAT, where the holder is root.

## Delivery in Red/Green slices

Each slice starts with failing tests.

1. **B2a, holder and endpoints.** Holder process, lock, control socket, U and N0, bridges, endpoint namespaces, veths, addresses and routes, plus idle exit and re-attach.
   - These tests run on the Cloud host, because unprivileged namespaces, bridges and veths work here.
   - Integration tests enter endpoint namespaces with `nsenter` and check TCP between two members, and that members of different networks can't connect.
   - Unit tests cover interface naming and routing plans.
2. **B2b, container wiring.**
   - `attach` at every start path, and the `config.json` namespace paths.
   - Generated `resolv.conf` and `hosts`.
   - pidfd-based detach, and hot-plug for `connect`/`disconnect`.
   - Lifecycle tests use the fake runtime and a real holder.
3. **B2c, resolver.**
   - Message parsing and answers as unit tests.
   - Integration tests query `127.0.0.11` inside an endpoint namespace for a name, an alias, a short ID, a PTR, an unknown name (forwarded), and a name on a network the querying container isn't on (no answer).
4. **B2d, Compose and docs.** A Compose test checks that one service resolves another. Update the README, FEATURES, the parity table, the deviation register, both changelogs and the dashboard.

## B2a as built

- **Netlink is hand-written** in `src/networks/netlink.rs`: six requests and their acknowledgements, about 250 lines with unit tests on the byte layout. That avoids a new dependency tree and the locked `rust-version` check.
- **The client maps U.** The holder unshares its user namespace and prints `unshared`. The client, still in the host namespace, then runs `newuidmap`/`newgidmap` with the subordinate ranges, or writes a single-user map and denies `setgroups` when they are missing. It answers `mapped`, and the holder prints `ready` once it listens. A client that starts the holder for a re-attach passes `--join-userns /proc/<pid>/ns/user`, so the new holder shares U with the running member instead of creating one.
- **Protocol in B2a:** `attach {container, endpoints[{network_id, address, prefix_len, gateway}], pid?}`, `detach {container}` and `status`. `started`, `connect` and `disconnect` come with B2b. The hidden `bocker internal-network-request JSON` sends one request and prints the reply; tests use it.
- **Clients take `<store>/network/start.lock`** around connect-or-start, so only one starts a holder. They retry once if a holder leaves between connect and reply.
- **Idle time** is 60 seconds after the last request with nothing attached. `BOCKER_NETWORK_HOLDER_IDLE_MS` overrides it for tests.
- **Re-attach removes stale links.** It deletes leftover `ethN` links in the reused namespace before creating new ones.
- **The holder is started as an orphan.** A middle process forks it in a new session and exits, so init adopts it. A long-lived client such as the monitor never keeps an exited holder as a zombie. The holder prints `unshared <pid>` so the client can map it.
- **Open for B2b: `setgroups`.** With no `newgidmap`, U denies `setgroups`. Joining it needs no `setgroups` call, as `nsenter --preserve-credentials` shows, but youki may make one. `tests/packages/bocker/shared_namespace.sh` checks this and verification step 1 together on a Linux machine. Depending on the result, either nothing changes, or user-defined networks require `newuidmap`/`newgidmap`, or B2b switches to the re-exec alternative.

## B2b to B2d as built

The parts that don't involve the runtime:

- **Privileged refusal (decision 1).** `create`, `run`, Compose and `network connect` read the container's bounding capability set and refuse `CAP_SYS_ADMIN` or `CAP_NET_ADMIN` on a user-defined network; `--privileged` and `--cap-add ALL` include both. Recorded in the deviation register.
- **Generated files.** Every start (`start`, `run`, `restart` and the monitor's restarts all go through one function) writes `<bundle>/resolv.conf` and `<bundle>/hosts` and bind-mounts them read-only. `resolv.conf` holds `nameserver 127.0.0.11`, the host's `search` lines and `options ndots:0`; `hosts` holds localhost and the hostname on each address, primary network first. A user mount at either path wins, and a container that leaves every network loses the mounts on its next start.
- **`started {container, pid}`.** The holder checks that the process is in the member's endpoint namespace (a process it cannot see, outside U, is not), keeps a pidfd and detaches the member when it becomes readable.
- **`connect {container, endpoint}` and `disconnect {container, network_id}`.** A new link takes the lowest free `ethN`. Leaving the network with the default route moves the route to another link. Since 0.38.0, the route always goes to the link with the highest gateway priority, then to the first by network name, as in Docker.
- **CLI hot-plug.** `network connect` and `disconnect` send these requests only to a running holder, never starting one. A reply that the container is not attached means it isn't running in the holder, and only the record changes.

Container wiring, built on the planned approach without the Linux check:

- **Every start** of a container with endpoints asks the holder to `attach` it (names included), then sets the spec's `user` namespace to `/proc/<holder>/ns/user` and its `network` namespace to `/proc/<holder>/fd/<n>`, and removes `uidMappings` and `gidMappings`. The container's own mappings are saved in `<bundle>/id-mappings.json`: they come back when it leaves every network, and `exec --user` checks against them. A start fails clearly if the holder's `/proc/<pid>/uid_map` or `gid_map` doesn't cover them (a non-root user without `newuidmap`).
- **After the runtime starts**, the workload's PID goes to the holder as `started`, from the CLI for detached and foreground runs alike. The monitor, foreground runs and failed launches send `detach` when the workload ends. A `started` for a process that is gone detaches the member, and a "not attached" reply means the monitor got there first; neither is an error.
- **A start that finds no holder** re-attaches every running networked container with its PID first, so the new holder joins their user namespace (verification step 6).
- **Long store paths.** A Unix socket address is limited to 108 bytes, so a long store path reaches `holder.sock` through `/proc/self/fd/<directory fd>/holder.sock`.

Resolver (B2c):

- **Sockets.** UDP and TCP on `127.0.0.11:53`, bound in each endpoint namespace by a thread that joined it, and watched by the holder's single `poll` loop with the control socket, the upstream socket and the workload pidfds.
- **Names** come with each endpoint: the container name, its network-scoped aliases and its 12-character short ID. A query is answered from members on the networks the querying container shares with them.
- **Forwarding.** The upstream UDP socket is opened in the host's network namespace before the holder unshares its own; the holder can't go back later. Upstreams are the IPv4 `nameserver` lines of the host's `/etc/resolv.conf`, or `BOCKER_DNS_UPSTREAM`. Forwarded queries get a fresh ID and wait up to 5 seconds. TCP queries are forwarded over the same UDP socket.
- **Per-container servers (added after B3).** `attach` takes an optional `dns` list, from `--dns` (`IP` means port 53). A member with one forwards to its first IPv4 server instead of the host's. The socket is now opened even when the host has no resolvers. A reply counts only if it comes from the server that query was sent to. `--dns-search` and `--dns-option` go into the generated `resolv.conf`, which adds `ndots:0` unless the user set `ndots`. `--add-host` entries follow the container's own lines in `hosts`. The same function now also writes `resolv.conf` for isolated and host-network containers when one of those options is given (see `src/networks/files.rs`).
- **Parsing** is hand-written in `src/networks/dns.rs`, with unit tests.

Compose (B2d) needed no new code: service names were already stored as aliases in B1. `tests/packages/bocker/container_networks.rs` checks that one service reaches another by name.

**Testing without youki.** The `container_networks` suite uses a fake runtime that does what youki should with this spec: it joins the user and network namespaces given by path (with `nsenter`) and runs the process on the host filesystem. Connectivity, isolation, hot-plug, names, re-attach after a holder crash, ports and Compose are therefore tested for real, but youki's own handling of the spec is not.

## Verification only a Linux guest can do

The Cloud host blocks the mount namespace operations youki needs:

1. **youki joins U by path.** youki in rootless mode accepts a `user` namespace path with no mappings, plus a `network` path of the form `/proc/<pid>/fd/<n>`, both with and without `setgroups` denied. This is the first check. Run `tests/packages/bocker/shared_namespace.sh BOCKER ALPINE_ARCHIVE`. If it fails, switch to the re-exec alternative before B2b.
2. Two `alpine` containers on one network reach each other with `ping -c1 other` and `nc`, and `nslookup other` returns the stored address.
3. A third container on another network can't reach either of them.
4. `docker compose` style: a web service reaches `db` by name.
5. `-p` still publishes from a networked container.
6. `kill -9` of the holder, then `bocker start` of another member, restores connectivity.

## Decisions (accepted)

All three were accepted as recommended. Decision 1 lands with B2b, decision 2 with B2c and decision 3 with B2a.


1. **Privileged containers on shared networks.** Recommendation: refuse `--privileged` and `--cap-add SYS_ADMIN|NET_ADMIN` together with a user-defined network, with an error that names the shared namespace, and record it as a deviation. The alternative is to allow them and document the risk, as rootless Podman does.
2. **Unknown names.** Recommendation: forward them to the host's resolvers now. It makes B3 a networking change only, and a lookup that succeeds while the connection fails is easier to diagnose than a lookup that fails. The alternative is to answer only member names until B3.
3. **Holder idle timeout.** Recommendation: 60 seconds. Longer keeps quick restarts cheap; zero tears N0 down between every `run --rm`.
