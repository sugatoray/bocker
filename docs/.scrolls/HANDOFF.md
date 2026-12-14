# HANDOFF.md — Change of Guard

## Current state

PR #110 (`claude/funny-gates-pgspc0` into `codex/add_bocker`) is open with 34 commits. The user does not want to merge yet.

Networks slices B2 (`08f5ce6`, `8c5f2ff`, `ba15ccc`, `14d8566`) and B3 (`653d41a`) are built. Both use the planned approach, in which youki joins the holder's user and network namespaces by path. That approach is unverified on a real Linux machine; it is the **user to-do** at the top of `docs/.scrolls/PLAN.md`.

B3, outbound access from user-defined networks (design: `docs/design/networks-b3.md`):

- **Outbound TCP.**
  - An nftables table `ip bocker` in the holder's namespace redirects TCP from bridges of non-internal networks, unless it is bound for a Bocker subnet, to a holder listener.
  - The holder reads `SO_ORIGINAL_DST` and refuses destinations inside any active subnet.
  - A thread started before `unshare(CLONE_NEWNET)` stays in the host's namespace, then connects and relays (`networks/holder/outbound.rs`).
- **No `nft`.** If `nft` is missing or fails, the holder logs "no outbound access" and `status` reports `"outbound": false`.
- **`--internal`.** It now gives no default route; the route goes through the first non-internal network, and `disconnect` follows the same rule. A member with only internal networks gets SERVFAIL for outside names. `Attachment` carries `internal`, read from the network record by `Store::attachments`.
- **Test fake.** The `container_networks` fake runtime now joins namespaces with `os.setns` in `preexec_fn`. Wrapping the workload in `nsenter` raced the `started` check.
- **Docs.** Deviations (TCP only, needs `nft`, reset instead of refusal, two threads per connection) are recorded in `meta/DOCKER_DEVIATION.md`. Docs, changelogs, the dashboard and the scrolls are updated.

## Verification

At umask 022, as `tester`, every suite passes:

| Suite | Passed |
|---|---|
| `container_networks` (3 new, run 3 times) | 10 |
| `network_holder` (resolver test extended) | 8 |
| unit tests (1 new) | 28 |

lifecycle 70, features 36, local_registry 12, registry_push 10, container_files 10, oci_archive 3 and standalone 30 also pass. The rust-version test passes as root. No holders are left behind, and clippy shows only the three older warnings.

One new test passed at once: `a_member_cannot_use_the_way_out_to_reach_another_network`. It is a regression guard, not Red.

## Open work

- **User to-do:** run `shared_namespace.sh` on a Linux machine, then the design note's verification list.
  - If only the `newuidmap` case starts, require `uidmap` for networked containers (a deviation).
  - If neither starts, switch to the re-exec alternative.
- **Next:** `--dns`, `--dns-search` and `--add-host`. Then decide whether outbound UDP and ICMP are worth a userspace relay.
- **Breaking changes to call out on release:**
  - `inspect` returns an array;
  - `ps` columns changed;
  - privileged containers are refused on user-defined networks, including Compose's default network;
  - networked containers share one user namespace and need `uidmap` for non-root users;
  - outbound access from user-defined networks needs `nft` and carries TCP only.
- **Gaps:**
  - SCTP;
  - volume drivers, options, propagation and `--volumes-from`;
  - `ps`/`inspect` formats and filters;
  - image file ownership for non-root users.
- **Still open:** the stricter-than-Docker capability defaults.
