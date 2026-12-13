# HANDOFF.md — Change of Guard

## Current state

Three changes landed on `claude/funny-gates-pgspc0` since the last update, all test-first. PR #110 now holds 21 commits; the user does not want to merge yet.

1. Networking slice B1 (`7f6afc6`): `networks.rs` stores networks in `<store>/networks/<name>.json`, allocates subnets and addresses, and backs the `network` subcommands. Container records gained `network_mode` and a `networks` endpoint map; network membership is computed from the records. `create_network`, `new_endpoint` and `container_network` expect the caller to hold the store lock. `make_spec` isolates every mode except `host`. Compose creates `<project>_default` and declared networks, joins services with their name as an alias, connects extra networks after create, and removes the project's networks on `down`.
2. Cheap deviations, part 1 (`d8add6b`): `-v` creates missing host directories; binds and volumes use `rbind`; `--mount` accepts `bind-recursive`.
3. Cheap deviations, part 2 (`b78d438`): the user chose to always print an array from `inspect` and to match Docker's full `ps` output. `containers/listing.rs` holds durations, truncation, port grouping and column alignment. Each execution writes `started-at`, and the exit time is the `exit-code` file's time.

New deviations are in `meta/DOCKER_DEVIATION.md` and flagged in the PR: network members stay isolated until B2, there is no `bridge` network, a `none` container may be connected, and the Compose default network has no outbound access. `inspect` and `ps` keep smaller differences listed there.

## Verification

- Red/Green: four network tests, one mount test and two `inspect`/`ps` tests failed first. The unit tests for durations, truncation and port grouping were written with the code.
- Full suite at `b78d438` under umask 022 as a non-root user: 30 of 31 standalone (the rust-version test passes as root), 10 container_files, 34 features, 69 lifecycle, 12 local_registry, 3 oci_archive, 10 registry_push and 11 unit tests. Lifecycle passed three runs in a row after the exit-code wait fix. Clippy shows only the three earlier warnings.
- Nothing from these slices has run on the bundled runtime. On a Linux guest, check that `run --network app alpine ip addr` still shows only loopback, that `-v` creates a host directory and a nested mount shows through a bind, and the updated `pause.sh`, `prune.sh` and `runtime.sh`. The earlier runtime checklist (UDP, ranges, volumes, users, limits, health) is still outstanding.

## Open work

- Next by the user's order: slice B2. Write a short design note first on shared rootless network namespaces and a resolver for network members and Compose service names, then implement.
- Breaking output changes to call out on release: `inspect` returns an array, and `ps` columns and status words changed.
- Gaps: SCTP; volume drivers, options, propagation and `--volumes-from`; `ps`/`inspect` formats and filters; image file ownership for non-root users.
- Decision still open: containers start with no capabilities and no-new-privileges, which is stricter than Docker.
