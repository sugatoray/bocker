# Design note: outbound UDP from user-defined networks (B3 follow-up)

Status: built. Extends [`networks-b3.md`](networks-b3.md), which added outbound TCP. ICMP (`ping`) was considered and deferred; see the end of this note.

## Goal

Members of a network that isn't `--internal` exchange UDP with hosts outside Bocker's networks. That covers NTP, HTTP/3, DNS servers asked directly, metrics and log exporters, STUN/WebRTC and WireGuard clients. Replies reach the container from the address it sent to, and the datagrams leave from the host.

## Why not the TCP approach

`redirect` rewrites the destination. For TCP, `SO_ORIGINAL_DST` recovers it from connection tracking, but nothing comparable works for an unconnected UDP socket. And a reply must come from the original destination, which a socket bound to the gateway can't do.

## Approach: TPROXY in the holder's namespace

1. **Rule.** The `ip bocker` table gets a second chain:

   ```
   chain transparent {
     type filter hook prerouting priority mangle; policy accept;
     iifname @outbound ip daddr != @subnets meta l4proto udp tproxy to :PORT meta mark set 1 accept
   }
   ```

   `tproxy` hands the datagram to a socket without rewriting it.
2. **Routing.** Netlink adds a rule `fwmark 1 lookup 100` and the route `local default dev lo table 100`, so marked packets are delivered locally whatever their destination. Unmarked traffic, including replies to containers, routes as before.
3. **`br_netfilter`.** The holder writes 0 to `/proc/sys/net/bridge/bridge-nf-call-{iptables,ip6tables,arptables}` in its namespace. With the module loaded on the host, a new namespace runs the IP prerouting hooks for bridged frames at the bridge. IP input then drops the socket `tproxy` attached, and the datagram ends as "no port". Found while building this; see WISDOM.
4. **Listener.** A socket with `IP_TRANSPARENT` and `IP_RECVORIGDSTADDR`, bound to `0.0.0.0:PORT`. `recvmsg` gives the sender and the original destination. If the destination is inside any active subnet, the datagram is dropped, as in the TCP guard.
5. **Flows.** The first datagram from a (container address, destination) pair opens a flow of two sockets:
   - **The container side** lives in the holder's namespace. It has `IP_TRANSPARENT` and `SO_REUSEADDR`, so several containers can talk to one destination. It is bound to the destination and connected to the container. Its replies leave with the destination as their source. `tproxy` delivers the flow's later datagrams to this socket directly, because it matches their exact addresses.
   - **The destination side** lives in the host's namespace and is connected to the destination. The host-side thread creates it on request, over a channel. A socket belongs to the namespace it was created in, so the main thread can use it afterwards.

   Both sockets are non-blocking, and the holder's poll loop watches them.
6. **Expiry.** As in Linux's connection tracking, a flow closes after 30 s idle, or 120 s once it has seen a reply. `BOCKER_UDP_FLOW_IDLE_MS` overrides both, for tests. While flows exist, the loop wakes at least every second. A destination-side error, such as a refused port, closes the flow. A flow is refused once 4096 are open.
7. **Status.** `status` reports `udp_flows`.

## Deviations (in `meta/DOCKER_DEVIATION.md`)

- Replies are accepted only from the address the container sent to. Docker's masquerading behaves much the same.
- No broadcast or multicast.
- ICMP errors aren't passed back: a closed port is a timeout in the container, not `ECONNREFUSED`.
- Needs `nft` with the `tproxy` expression and `IP_TRANSPARENT` in the holder's own user namespace. Both worked on this host without privilege.

## Tests

`container_networks.rs`:

- **Round trip.** Two datagrams in one flow to a UDP echo server on the host's address. The replies come from that address and port, and the server sees the host as the sender. *(Red first.)*
- **Expiry.** A flow appears in `status` and closes after the shortened idle time. *(Red first.)*
- **`--internal`.** An internal member fails with "unreachable". This test and the next passed at once, as guards.
- **Isolation.** A member can't reach another network's UDP server by address.

A netlink unit test covers the rule and route layouts.

## ICMP (`ping`): deferred

Relaying echo without root needs two things:

- **A host-side ping socket.** This requires the host's `net.ipv4.ping_group_range` to include the user's group. It is `1 0` (off) on this host, so it can't be tested here.
- **A raw-socket responder in the holder's namespace.** It would need the namespace's own echo replies turned off. Otherwise every ping would succeed falsely.

Only echo would work; `traceroute` wouldn't. The value is mostly diagnostic, so `ping` is documented as unsupported instead.
