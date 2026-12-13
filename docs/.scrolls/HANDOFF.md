# HANDOFF.md — Change of Guard

## Current state

Four changes landed this session on `claude/funny-gates-pgspc0`, all test-first:

1. Volumes and mount options (`47fff06`): `volumes.rs` and `containers/mounts.rs`.
2. Networking slice A (`bd06915`): UDP publishing, port ranges, `-P`/`--publish-all` and `--expose`, in `ports.rs`.
3. `BOCKER_PUBLISH_ADDRESS` (`2001727`): `ports::default_host` supplies the host address for `-p` without an IP, `-P` and Compose `ports`. It is read at create time and stored in `publish.json`. An invalid value fails before anything is created.
4. `meta/DOCKER_DEVIATION.md` (`2001727`): a register of supported features that behave differently from Docker. MAINTAINERS requires updating it with each deviation; the parity table, README, FEATURES and GAP_CONTEXT link to it.

The user chose loopback plus the setting over matching Docker's all-interfaces default, and chose not to merge PR #110 yet. It holds 18 commits.

Decision still open: containers start with no capabilities and no-new-privileges, which is stricter than Docker. It is recorded in the deviation register.

## Verification

- Red/Green: each slice's new tests failed first. The UDP relay and range unit tests were written with the code, because the relay cannot join namespaces here.
- Full suite at `2001727` under umask 022 as a non-root user: 30 of 31 standalone (the rust-version test passes as root), 10 container_files, 31 features, 65 lifecycle, 12 local_registry, 3 oci_archive, 10 registry_push and 8 unit tests. Clippy shows only the three earlier warnings.
- Five slices have never run on the bundled runtime: volumes, UDP and ranges, users, limits, health and restart. The Cloud host blocks namespace mounts. On a Linux guest, check:
  - `bocker run -d --name dns -p 5353:53/udp alpine nc -lu -p 53`, then `echo hi | nc -u -w1 127.0.0.1 5353`, and the same with `BOCKER_PUBLISH_ADDRESS=0.0.0.0` from another machine;
  - `-p 8000-8001:80-81` and `-P` with `bocker port`;
  - a named volume persisting across runs, a file bind, `--tmpfs`;
  - `-u 1000 --group-add 44`, `-m 64m`, `--restart on-failure:2` and `--health-cmd true`.

## Open work

- Offered next, pending the user's choice: networking slice B1, then the cheap deviation fixes (both new PLAN tickets), then slice B2.
  - B1 is network commands and stored config.
  - B2 is shared network namespaces with a resolver, and needs a design note first.
- Gaps: SCTP publishing; volume drivers, options, `volume update`, propagation and `--volumes-from`; container copy, export, diff and commit ignore live volume contents; image file ownership for non-root users.
- Registry follow-ups: cross-repository manifest lists, whole indexes under one local reference, `manifest inspect --verbose`, identity tokens and storing logins through helpers.
