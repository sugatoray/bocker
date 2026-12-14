# HANDOFF.md — Change of Guard

## Current state

PR #110 (`claude/funny-gates-pgspc0` into `codex/add_bocker`) is open with 31 commits, and its description covers B2b to B2d. The user does not want to merge yet.

The user has no Linux machine for `tests/packages/bocker/shared_namespace.sh`, so it is now a **user to-do** at the top of `docs/.scrolls/PLAN.md`. They asked to finish slice B2 without it, Red/Green, on the planned approach: youki joins the holder's user and network namespaces by path.

Networks slice B2 is built:

- **B2b part 1 (`08f5ce6`):**
  - privileged containers refused on user-defined networks;
  - generated `resolv.conf` and `hosts`;
  - holder `started` (pidfd), `connect` and `disconnect`;
  - CLI hot-plug.
- **B2b part 2 (`8c5f2ff`):**
  - every start attaches to the holder and points `config.json` at its namespaces, without mappings; the container's own mappings are kept in `id-mappings.json`;
  - `started` is sent after launch, and `detach` from the monitor, foreground runs and failed launches;
  - running members are re-attached when the holder died;
  - long store paths reach the socket through `/proc/self/fd`.
- **B2c (`ba15ccc`):** the resolver at `127.0.0.11`, covering names, aliases and short IDs, A, empty AAAA and PTR, with forwarding to the host's resolvers (`BOCKER_DNS_UPSTREAM` overrides).
- **B2d (`14d8566`):** a Compose test that a service reaches another by name; it passed at once, because B1 already stored service names as aliases. Docs, deviations, changelogs, SPEC, the dashboard and the design note are updated.

The new `container_networks` suite tests connectivity for real with a fake runtime that joins namespaces given by path through `nsenter`. youki's own handling of such a spec is the one unverified piece.

## Verification

At umask 022, as `tester`, every suite passes. The new suites:

| Suite | Passed |
|---|---|
| `container_networks` (new) | 7 |
| `network_holder` | 8 |
| unit tests | 27 |

lifecycle 70, features 36, local_registry 12, registry_push 10, container_files 10, oci_archive 3 and standalone 30 also pass; the rust-version test passes as root. No holders are left behind, and clippy shows only the three older warnings.

## Open work

- **User to-do:** run `shared_namespace.sh` on a Linux machine, then the design note's verification list.
  - If only the `newuidmap` case starts, require `uidmap` for networked containers (a deviation).
  - If neither starts, switch to the re-exec alternative.
- **B3:** outbound access from user-defined networks (rootless NAT; makes `--internal` meaningful). Then `--dns`, `--dns-search` and `--add-host`.
- **Breaking changes to call out on release:**
  - `inspect` returns an array;
  - `ps` columns changed;
  - privileged containers are refused on user-defined networks, including Compose's default network;
  - networked containers share one user namespace and need `uidmap` for non-root users.
- **Gaps:**
  - SCTP;
  - volume drivers, options, propagation and `--volumes-from`;
  - `ps`/`inspect` formats and filters;
  - image file ownership for non-root users.
- **Still open:** the stricter-than-Docker capability defaults.
