# HANDOFF.md — Change of Guard

## Current state

PR #110 (`claude/funny-gates-pgspc0` into `codex/add_bocker`) holds 23 commits; the user does not want to merge yet. Since the last handoff, the only change is a design note. No code changed.

- `docs/design/networks-b2.md` (`6827c81`) proposes networking slice B2: containers on a user-defined network reach each other and resolve names through `127.0.0.11`.
  - A per-store `bocker internal network-holder` process owns a shared user namespace, one bridge per active network, and each running member's network namespace (kept by file descriptor).
  - Each start rewrites `config.json` to join those namespaces by path, and adds generated `resolv.conf` and `hosts` files.
  - The holder detaches endpoints through pidfds and exits 60 seconds after it goes idle.
- The note rests on a spike run here as `tester`: a process can join a shared network namespace only through its owning user namespace, so containers on user-defined networks must share one (Podman's rootless model). Unprivileged namespaces, bridges, veths and a socket on `127.0.0.11:53` all work on this host. youki doesn't run here.
- B2 is split into Red/Green slices B2a (holder and endpoints), B2b (container wiring), B2c (resolver) and B2d (Compose and docs).

The earlier slices (networks B1, mount fixes, `inspect` array, Docker `ps`) are recorded in SPEC; their verification numbers are unchanged: full suite green at `b78d438`.

## Waiting on the user

Three decisions in the note, all with recommendations:

1. Refuse `--privileged` and `--cap-add SYS_ADMIN|NET_ADMIN` on user-defined networks, since they would control the shared namespace.
2. Forward unknown DNS names to the host's resolvers now, before outbound access exists.
3. Use a 60-second holder idle timeout.

Once they're answered, start B2a test-first.

## Open work

- First Linux-guest check for B2: whether rootless youki accepts a `user` namespace path with no mappings and a `network` path of the form `/proc/<pid>/fd/<n>`. If not, use the note's fallback of running youki inside the shared namespace.
- Nothing from the networks, mount, `inspect` or `ps` slices has run on the bundled runtime. The checklist in the PR body is still outstanding, as are the earlier UDP, volume, user, limit and health checks.
- Breaking output changes to call out on release: `inspect` returns an array, and `ps` columns and status words changed.
- Gaps: SCTP; volume drivers, options, propagation and `--volumes-from`; `ps`/`inspect` formats and filters; image file ownership for non-root users.
- Decision still open: containers start with no capabilities and no-new-privileges, which is stricter than Docker.
