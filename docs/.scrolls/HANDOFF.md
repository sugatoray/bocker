# HANDOFF.md — Change of Guard

## Current state

PR #110 (`claude/funny-gates-pgspc0` into `codex/add_bocker`) is open; the user does not want to merge yet.

This session built the parts of networking slice B2b that don't depend on the Linux check, with Red/Green TDD:

- **Privileged refusal (accepted decision 1).** `networks::check_shareable` reads the spec's bounding capabilities. `create`, `run`, Compose and `network connect` refuse `CAP_SYS_ADMIN` or `CAP_NET_ADMIN` (so `--privileged` and `--cap-add ALL` too) on a user-defined network. A Compose `privileged` service now needs `network_mode: none` or `host`. New deviation row.
- **Generated `resolv.conf` and `hosts`** (`src/networks/files.rs`). Written into the bundle at every start and bind-mounted read-only; a user mount at either path wins; removed when the container is on no user-defined network. `start_locked` now reads and writes `config.json` once for both this and the port relay hook. `networks::ordered_endpoints` gives the interface order (primary first). Nothing answers at `127.0.0.11` until B2c; new deviation row says so.
- **Holder requests** `started {container, pid}` (pidfd watched in the poll loop; the member detaches when the workload exits; the pid must be in the member's namespace), `connect {container, endpoint}` and `disconnect {container, network_id}` (lowest free `ethN`; the default route moves to the lowest remaining link).
- **CLI hot-plug.** `network connect`/`disconnect` call `holder::request_running`, which never starts a holder. A "not attached" reply (`holder::NOT_ATTACHED`) means only the record changes.

Nothing calls `attach` or `started` at container start yet, so containers still aren't connected.

## Verification

At umask 022, as `tester`:

| Suite | Passed |
|---|---|
| `network_holder` | 6 (3 consecutive runs, no holders left) |
| unit tests | 20 |
| lifecycle | 70 |
| features | 36 |
| local_registry | 12 |
| registry_push | 10 |
| container_files | 10 |
| oci_archive | 3 |
| standalone | 30, plus the rust-version test passing as root |

`cargo fmt` is clean; clippy shows only the three older "can be collapsed" warnings. The dashboard test passes.

## Waiting on the user

The user runs `sh tests/packages/bocker/shared_namespace.sh /abs/path/to/bocker alpine.tar` on a Linux machine with the bundled youki and pastes its output. That decides the rest of B2b (attach at every start, the `config.json` namespace rewrite, `started` after the runtime starts):
- **Both cases start:** keep the plan.
- **Only the `newuidmap` case starts:** networked containers require `uidmap`, recorded as a deviation.
- **Neither starts:** use the design note's re-exec fallback.

## Open work

- After B2b: B2c (resolver) and B2d (Compose and docs).
- Nothing from the networks, mount, `inspect` or `ps` slices has run on the bundled runtime. The checklist in the PR body is still outstanding.
- Breaking changes to call out on release: `inspect` returns an array; `ps` columns and status words changed; privileged containers are refused on user-defined networks (including Compose's default network).
- Gaps: SCTP; volume drivers, options, propagation and `--volumes-from`; `ps`/`inspect` formats and filters; image file ownership for non-root users.
- Decision still open: containers start with no capabilities and no-new-privileges, which is stricter than Docker.
