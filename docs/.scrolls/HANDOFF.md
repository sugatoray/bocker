# HANDOFF.md — Change of Guard

## Current state

PR #110 (`claude/funny-gates-pgspc0` into `codex/add_bocker`) is open with 36 commits. The user does not want to merge yet.

Networks are built through slice B3 (`653d41a`): outbound TCP, and `--internal` with no route and no forwarded names. The DNS options followed in `36ecca6`. All of it uses the planned approach, in which youki joins the holder's namespaces by path. That approach is unverified on a real Linux machine; it is the **user to-do** at the top of `docs/.scrolls/PLAN.md`.

What `36ecca6` added:

- **Options.** `create`, `run` and Compose take `--dns`, `--dns-search`, `--dns-option` (alias `--dns-opt`) and `--add-host`. In Compose the keys are `dns` and `dns_search` (a string or a list), `dns_opt`, and `extra_hosts` (a list or a mapping).
- **The record.** It stores them as `dns`, `dns_search`, `dns_options` and `extra_hosts`. `DnsSettings` is flattened into `Container`, and `inspect` shows them.
- **Generated files.** `networks::files::apply(bundle, record, spec)` now handles every mode:
  - **user-defined network:** `127.0.0.11`, with the search domains and options (`ndots:0` unless set), and `hosts` ending with the `--add-host` entries;
  - **isolated:** a generated `resolv.conf` and `hosts` only when options are given;
  - **host network:** the host's `resolv.conf` bind, now added at start, not create (older containers' create-time mount is stripped), or a generated one when options are given; with `--add-host`, the host's `/etc/hosts` plus the entries.
- **`host-gateway`.** It maps to `BOCKER_HOST_GATEWAY_IP`, or to the host's default-route address, worked out at start.
- **Holder.**
  - `attach` takes `dns` (`IP` or `IP:PORT`), and a member forwards to its first IPv4 server.
  - The upstream socket is opened even with no host resolvers.
  - A reply counts only from the server asked.
  - `status` lists each member's `dns`.

## Verification

At umask 022, as `tester`, every suite passes:

| Suite | Passed |
|---|---|
| features (1 new) | 37 |
| lifecycle (3 new) | 73 |
| network_holder (1 new) | 9 |
| container_networks (1 new) | 11 |
| unit tests (2 new) | 30 |

standalone 30 (the rust-version test passes as root), container_files 10, local_registry 12, oci_archive 3 and registry_push 10 also pass. No holders are left behind. clippy shows two older warnings: the third disappeared with the moved host `resolv.conf` code. Every new test failed first (unknown flags, an unknown Compose field, host-resolver answers, no `dns` in `status`) and passes now.

## Open work

- **User to-do:** run `shared_namespace.sh` on a Linux machine, then the design note's verification list.
  - If only the `newuidmap` case starts, require `uidmap` for networked containers (a deviation).
  - If neither starts, switch to the re-exec alternative.
- **Next:** decide whether outbound UDP and ICMP are worth a userspace relay. IPv6 `--dns` servers are not forwarded to.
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
