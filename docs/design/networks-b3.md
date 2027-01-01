# Design note: outbound access from user-defined networks (slice B3)

Status: built. Follows [`networks-b2.md`](networks-b2.md), whose network holder this extends.

## Goal

Containers on a user-defined network reach hosts outside Bocker's networks, as Docker's NAT on the bridge lets them. Containers whose networks are all `--internal` don't, which gives `--internal` its meaning.

Out of scope: UDP other than DNS (added later, see [`networks-b3-udp.md`](networks-b3-udp.md)), ICMP (`ping`, deferred there), IPv6, and the default `bridge` network.

## Constraints

- Bocker has no privilege on the host. It can't route or masquerade a container's packets there.
- The holder's namespace N0 holds the bridges. The holder is root in the shared user namespace U, so it can manage netfilter in N0, but N0 has no link to the host.
- Network namespaces belong to threads. After `unshare(CLONE_NEWNET)` the holder's main thread can't go back to the host's namespace, because `setns` into it needs privilege over the initial user namespace. A thread that already exists stays where it was, and threads it starts share its namespace.

## Approach: a userspace TCP proxy in the holder

1. **The host-side thread.** Before the holder leaves the host's network namespace, it starts one thread there, just as it opens the DNS upstream socket there. The thread waits on a channel for `(destination, connection)` pairs. For each pair it starts a relay thread, which:
   - connects to the destination from the host's namespace, with a 10 s timeout;
   - copies bytes both ways, passing each half-close along.

   If the connect fails, the container's connection is reset.
2. **The redirect.** In N0 the holder loads this nftables table, through `nft -f -`:

   ```
   table ip bocker {
     set outbound { type ifname; }
     set subnets  { type ipv4_addr; flags interval; }
     chain prerouting {
       type nat hook prerouting priority dstnat; policy accept;
       iifname @outbound ip daddr != @subnets meta l4proto tcp redirect to :PORT
     }
   }
   ```

   `PORT` is a listener the holder binds on `0.0.0.0` in N0. Each bridge adds its subnet to `subnets` when it is created and removes it when it is deleted. Only bridges of networks that are not internal join `outbound`.
3. **Accept.** The listener is one more entry in the holder's poll loop. For each connection the holder reads `SO_ORIGINAL_DST`:
   - if the destination is inside any active network's subnet, it resets the connection;
   - otherwise it sends the connection to the host-side thread.

   This guard is the real boundary. The `subnets` exclusion in the rule only saves a round trip, and it keeps same-bridge traffic out of the proxy if a host has `br_netfilter` loaded.
4. **Routes.** As in Docker, an internal network gives no default route. The default route goes through one of the container's networks that is not internal: the one with the highest gateway priority, then the first by name. A container whose networks are all internal has no default route, so outside addresses fail at once with "Network is unreachable". `disconnect` hands the route to the next one by the same rule.
5. **DNS.** The resolver at `127.0.0.11` still answers names on the container's networks. For a member with only internal networks it answers other names with SERVFAIL instead of forwarding them, since a forwarded query would be a way out. Docker 26 and later also stops forwarding for internal networks.

IP forwarding in N0 stays off, so the bridges stay isolated from each other. Nothing is routed between them.

## Why not slirp4netns or pasta

They aren't on every host, and they aren't on this one. They would give each container its own stack, which doesn't fit the shared N0 with its bridges. `nft` is the only new host tool, and it is common. When `nft` is missing or the kernel refuses the table, the holder logs "no outbound access" and works as before. `internal-network-request '{"op":"status"}'` reports `"outbound"`.

## Deviations (recorded in `meta/DOCKER_DEVIATION.md`)

- Only TCP leaves, plus DNS through the resolver. No other UDP and no ICMP. UDP was added later; ICMP stays out (see [`networks-b3-udp.md`](networks-b3-udp.md)).
- To a destination, a container's connection comes from the host's address, as with Docker's masquerading. A refused or unreachable destination resets a connection that the container saw as already open, where Docker reports the refusal at connect time.
- Each relayed connection uses two threads, with no limit on their number.
- The rule needs `nft` on the host, found on `PATH` or in `/usr/sbin`, `/sbin`, `/usr/bin` or `/bin`.

## Tests

- `container_networks.rs` uses the fake runtime, which joins the holder's namespaces with `os.setns` before exec, as youki does. It covers:
  - a member reaching a host TCP server on the host's address, the connection arriving from the host;
  - an `--internal` member failing with "unreachable";
  - a member not reaching another network's container by address.
- `network_holder.rs` covers SERVFAIL for names outside an internal-only member's networks, and forwarding again once it joins a network with a way out.
- The unit test `an_internal_network_carries_no_default_route` covers route placement.
