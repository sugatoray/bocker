# HANDOFF.md — Change of Guard

## Current state

PR #110 (`claude/funny-gates-pgspc0` into `codex/add_bocker`) holds 27 commits. The user does not want to merge yet.

The user accepted all three decisions in `docs/design/networks-b2.md` as recommended. That makes the note's status "accepted"; it now has a "B2a as built" section.
- Privileged containers are refused on shared networks (lands in B2b).
- Unknown names are forwarded to the host's resolvers (lands in B2c).
- The holder's idle timeout is 60 seconds (built in B2a).

This session built networking slice B2a and a follow-up fix:

- **`2ba4645`, the network holder** (`src/networks/holder.rs`, `src/networks/netlink.rs`). The hidden `internal-network-holder` command:
  - owns a shared user namespace and a network namespace with a `bk-<12hex>` bridge per network;
  - creates an endpoint namespace per attached container, with veths `eth0..n`, addresses and a default route on the first network;
  - is controlled over `<store>/network/holder.sock` with `attach`, `detach` and `status`, which tests send through the hidden `internal-network-request JSON`.

  The client maps the holder's user namespace from outside. It exits after 60 idle seconds (`BOCKER_NETWORK_HOLDER_IDLE_MS` in tests). Re-attach starts a holder that joins a running member's user namespace. Netlink is hand-written, with no new dependencies.
- **`5c7fa4b`, orphaned start.** The holder now starts through a double fork, so a long-lived caller never keeps it as a zombie. This commit also adds `tests/packages/bocker/shared_namespace.sh` for a Linux machine.
- Containers don't use the holder yet, so there's no user-visible change. README, FEATURES, the parity table and the deviation register are unchanged; both changelogs have one line.

## Verification

At `5c7fa4b`, umask 022, as `tester`:

| Suite | Passed |
|---|---|
| `network_holder` (new) | 4 (3 consecutive green runs) |
| unit tests | 18 |
| lifecycle | 69 |
| features | 34 |
| local_registry | 12 |
| registry_push | 10 |
| container_files | 10 |
| oci_archive | 3 |
| standalone | 30, plus the rust-version test passing as root |

Clippy shows only the three older "can be collapsed" warnings, and `cargo fmt` is clean. The verification script was dry-run here with a stand-in runtime, which checked everything up to youki itself.

## Waiting on the user

The user runs `sh tests/packages/bocker/shared_namespace.sh /abs/path/to/bocker alpine.tar` on a Linux machine with the bundled youki, then pastes its output. The result decides how B2b starts containers:
- **Both cases start:** keep the plan.
- **Only the `newuidmap` case starts:** networked containers require `uidmap`, recorded as a deviation.
- **Neither starts:** use the design note's re-exec fallback.

I last asked whether to continue meanwhile with the B2b parts that don't depend on the result:
- refusing privileged containers on shared networks;
- generated `resolv.conf` and `hosts`;
- the `started` and pidfd detach messages;
- hot-plug `connect` and `disconnect`.

Hold back the `config.json` namespace rewrite until the result arrives.

## Open work

- Nothing from the networks, mount, `inspect` or `ps` slices has run on the bundled runtime. The checklist in the PR body is still outstanding.
- Breaking output changes to call out on release: `inspect` returns an array, and `ps` columns and status words changed.
- Gaps: SCTP; volume drivers, options, propagation and `--volumes-from`; `ps`/`inspect` formats and filters; image file ownership for non-root users.
- Decision still open: containers start with no capabilities and no-new-privileges, which is stricter than Docker.
