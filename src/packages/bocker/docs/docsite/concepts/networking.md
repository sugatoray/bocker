# Networking

By default a Bocker container has an isolated network with loopback only; you choose when it reaches other containers, the host's network or the internet.

![Container networks in Bocker: the default, none, gives loopback only; --network host shares the host's network; a user-defined network connects its members through a network holder with a resolver at 127.0.0.11 and relays TCP and UDP to the outside; published ports listen on the host's loopback address](../images/networking.svg)

The same thing as text:

| Network | Other containers | Outside | How to choose it |
| --- | --- | --- | --- |
| `none` (the default) | No | No | Nothing to do |
| `host` | Through the host | Yes, every protocol | `--network host` |
| User-defined | Yes, by name, alias and short ID | TCP and UDP, unless `--internal`; no `ping` | `bocker network create NAME`, then `--network NAME` |

Published ports (`-p`) work on all of them except `host`, which needs none.

## Published ports

- `-p 8080:80` listens on `127.0.0.1:8080` and forwards to TCP port 80 in the container.
- `-p 5353:53/udp` forwards UDP. Each client gets its own flow, which closes after 90 seconds without a reply.
- `-p 0.0.0.0:8080:80` listens on every IPv4 interface. `BOCKER_PUBLISH_ADDRESS=0.0.0.0` (or `::`) changes the default for `-p`, `-P` and Compose `ports`. The address is saved when the container is created.
- `-p 0:80` takes a free port, and `-p 9000-9010:80` the first free port in a range. `-P` publishes every `EXPOSE`d port on free loopback ports.
- `bocker port NAME` shows where each port landed.

## User-defined networks

- A network gets the next free subnet from `172.18.0.0/16` onward, unless you pass `--subnet` (and `--gateway`). `--ip` picks a member's address on a network with a subnet you chose.
- Each start writes a read-only `/etc/hosts` and an `/etc/resolv.conf` that points at `127.0.0.11`, where members resolve each other. Other names go to the host's resolvers, or to the container's `--dns` servers.
- `bocker network connect` and `disconnect` change a running container's networks.
- All members run in one user namespace, owned by a helper process (the network holder) that Bocker starts on demand and that exits a minute after the last member stops.

## Why it works this way

A rootless user can't create a bridge on the host, or route and masquerade traffic. So the default network is isolated, and user-defined networks relay connections from the holder's namespace with nftables, in user space. Publishing on loopback by default keeps a container you start for testing off your local network.

## Trade-offs and limits

- **No `ping` from user-defined networks**, and no UDP broadcast or multicast. Use `--network host` for these.
- **`nft` with `tproxy`** is needed on the host for outbound access from user-defined networks. Without it, members stay local.
- **Privileged members aren't allowed.** `--privileged`, or `--cap-add` of `SYS_ADMIN`, `NET_ADMIN` or `ALL`, is refused on a user-defined network, because members share one user namespace.
- **Only the `bridge` driver** exists, without IPv6 or `-o` options. SCTP ports aren't supported.

See also: [5. Connect containers](../tutorial/05-connect-containers.md) · [`bocker network`](../reference/cli.md#bocker-network) · [Networking design](../../../../../../docs/design/networks-b3.md)
