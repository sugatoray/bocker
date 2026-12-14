# HANDOFF.md — Change of Guard

## Current state

PR #110 (`claude/funny-gates-pgspc0` into `codex/add_bocker`) is open with 38 commits. The user does not want to merge yet.

Networks are built through B3: outbound TCP (`653d41a`), the DNS options (`36ecca6`), and now outbound UDP (`97bd6d8`). All of it uses the planned approach, in which youki joins the holder's namespaces by path. That approach is unverified on a real Linux machine; it is the **user to-do** at the top of `docs/.scrolls/PLAN.md`.

The user chose to build the UDP relay and defer `ping`. What `97bd6d8` added (design: `docs/design/networks-b3-udp.md`):

- **The rule.** `ip bocker` gets a `transparent` chain at mangle priority. It applies `tproxy` to UDP from `@outbound` bridges, unless the destination is in `@subnets`, and marks it 1.
- **Routing.** Netlink adds `fwmark 1 lookup 100` and `local default dev lo table 100` (`netlink::fwmark_rule`, `netlink::local_default_route`).
- **`br_netfilter`.** The holder writes 0 to `bridge-nf-call-*` in its namespace. Without that, `tproxy`'s socket was dropped on the bridge path, and every datagram ended as `NoPorts`. This cost a debugging round; see WISDOM.
- **The relay.** It lives in `networks/holder/outbound/udp.rs`:
  - a transparent listener with `IP_RECVORIGDSTADDR`;
  - per (container, destination) flows: a transparent socket bound to the destination and connected to the container, plus a host-namespace socket that the host-side thread opens on request (`Job::Udp`);
  - the poll loop watches every flow socket;
  - flows idle out after 30 s, or 120 s once answered; `BOCKER_UDP_FLOW_IDLE_MS` overrides both; at most 4096 flows;
  - `status` reports `udp_flows`.
- **`ping`.** Deferred and recorded as a deviation. It needs the host's `ping_group_range` (`1 0` here) and a raw-socket responder, for mostly diagnostic value.

## Verification

At umask 022, as `tester`, every suite passes:

| Suite | Passed |
|---|---|
| container_networks (4 new, run 3 times) | 15 |
| unit tests (2 new) | 32 |
| lifecycle | 73 |
| features | 37 |
| network_holder | 9 |

standalone 30 (the rust-version test passes as root), container_files 10, local_registry 12, oci_archive 3 and registry_push 10 also pass. No holders are left behind, and clippy shows the two older warnings.

Two new tests failed first and pass now: the round trip and the flow expiry. The `--internal` and cross-network UDP tests passed at once and stay as guards.

## Open work

- **User to-do:** run `shared_namespace.sh` on a Linux machine, then the design note's verification list.
  - If only the `newuidmap` case starts, require `uidmap` for networked containers (a deviation).
  - If neither starts, switch to the re-exec alternative.
- **Next:** evaluate SCTP and other network drivers against Docker (the rest of the networks plan item), or move to the next plan item. IPv6 `--dns` servers are not forwarded to; `ping` is deferred.
- **Breaking changes to call out on release:**
  - `inspect` returns an array;
  - `ps` columns changed;
  - privileged containers are refused on user-defined networks, including Compose's default network;
  - networked containers share one user namespace and need `uidmap` for non-root users;
  - outbound access from user-defined networks needs `nft` (with `tproxy` for UDP) and carries no ICMP.
- **Gaps:**
  - SCTP;
  - volume drivers, options, propagation and `--volumes-from`;
  - `ps`/`inspect` formats and filters;
  - image file ownership for non-root users.
- **Still open:** the stricter-than-Docker capability defaults.
