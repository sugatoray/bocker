# 5. Connect containers

Put two containers on one network, so they reach each other by name.

**You'll need:** the previous steps.

## Why you need a network

By default a container has its own isolated network with loopback only: it can't reach other containers or the internet. Containers on the same **user-defined network** reach each other, and find each other by name.

## Create a network

```bash
bocker network create app
bocker network ls
```

```text
dab581b7bd026bfb34bf963ad172876920e7982d004f4132893eb979bf6c17c6
NETWORK ID     NAME   DRIVER   SCOPE
dab581b7bd02   app    bridge   local
3326bf6e1f43   host   host     local
ae0e6604422f   none   null     local
```

Bocker gives the network the next free subnet from `172.18.0.0/16` onward. `host` and `none` are built in.

## Start a server and a client on it

```bash
bocker run -d --name cache --network app redis:alpine
bocker run --rm --network app redis:alpine redis-cli -h cache ping
```

The second container prints `PONG`: it found `cache` by name through the network's resolver at `127.0.0.11`, which also knows network aliases (`--network-alias`) and 12-character short IDs.

## Connect a running container

```bash
bocker run -d --name web nginx:alpine
bocker network connect app web
```

`network connect` and `network disconnect` change a running container's networks in place.

## Reach the internet

Members of a network that isn't `--internal` can use TCP and UDP to the outside, which Bocker relays from the host. That needs `nft` on Linux. `ping` doesn't work there; use `--network host` when you need it.

## Clean up

```bash
bocker rm -f cache web
bocker network rm app
```

> [!NOTE]
> The `network` outputs on this page were recorded with Bocker 0.36.0 on Linux. The `run` commands weren't recorded.

## Recap

- The default network is isolated; a user-defined network connects its members.
- Members resolve each other by name, alias and short ID.
- `network connect` and `disconnect` work on running containers.

Reference: [`bocker network`](../reference/cli.md#bocker-network) · Concepts: [Networking](../concepts/networking.md) · Next: [6. Run a Compose project](06-run-a-compose-project.md) · Previous: [4. Keep data in a volume](04-keep-data-in-a-volume.md)
