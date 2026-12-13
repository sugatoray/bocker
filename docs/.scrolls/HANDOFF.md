# HANDOFF.md — Change of Guard

## Current state

All three container-configuration slices the user requested are done. Each slice was built test-first and ended with a scrolls update and a commit.

1. Health checks and restart policies (`d382133`): `containers/supervision.rs`, run by the detached monitor.
2. Resource limits, security flags and `update` (`9e13c73`): `containers/runtime_options.rs`.
3. Users and groups (this commit): `containers/users.rs`.

Slice 3 details:

- `create` and `run` accept `-u`/`--user USER[:GROUP]` and `--group-add`. `exec` accepts `-u`/`--user`.
- `users::resolve` reads `/etc/passwd` and `/etc/group` from the container root filesystem and never follows symlinks. A unit test pins this.
  - A user named without a group gets its supplementary groups from the group file. An explicit group replaces them, as in runc.
  - `--group-add` values are appended, sorted and deduplicated, with the primary GID removed.
  - `HOME` comes from the passwd entry: `/root` for an unknown UID 0, and `/` for other unknown numeric UIDs. It is passed as the default to `environment()`, so image `Env` and `-e` still win.
- The image `USER` applies when `--user` is absent. `make_spec` no longer rejects non-root image users.
- `users::mappings` keeps the single mapping (container root is the caller) unless the container needs a non-zero UID or GID.
  - For a non-zero ID it appends the caller's ranges from `/etc/subuid` and `/etc/subgid`, matched by name or UID and overridable with `BOCKER_SUBUID_FILE` and `BOCKER_SUBGID_FILE`. Container IDs start at 1.
  - It also requires `newuidmap` and `newgidmap` on `PATH`.
  - Errors name the missing range and suggest the `usermod` command.
- `exec --user` resolves against the stored root filesystem and must fit the existing mappings (`users::ensure_mapped`).
- Compose services accept `user` and `group_add`.
- Builder `RUN` steps under a non-root `USER` now go through the same resolution.

Decision for the user to revisit, from slice 2: containers still start with no capabilities and no-new-privileges, which is stricter than Docker. Images that switch users at runtime, such as `gosu` entrypoints, need `--cap-add SETUID --cap-add SETGID`.

## Verification

- Red/Green: four features tests failed first (name resolution and mappings, image user and overrides, error paths, Compose), plus one lifecycle test for `exec -u`. All pass now, along with the symlink unit test.
- Full suite under umask 022 as a non-root user: 30 of 31 standalone, 10 container_files, 25 features, 62 lifecycle, 12 local_registry, 3 oci_archive, 10 registry_push and 6 unit tests. The rust-version test passes as root. Clippy shows only the three earlier warnings.
- Not verified with the bundled runtime: the Cloud host blocks namespace mounts, and nothing here proves that youki applies multi-range mappings through `newuidmap`. On a Linux guest with a subordinate range, check:
  - `bocker run --rm -u 1000:1000 --group-add 44 alpine id`;
  - `bocker run --rm -m 64m alpine cat /sys/fs/cgroup/memory.max`;
  - `bocker run -d --restart on-failure:2 alpine false`, then `bocker inspect` for the restart count;
  - a `--health-cmd true` container turning `(healthy)` in `ps`.

## Open work

New ticket: image files stay owned by the caller, so other container users see them as root-owned. Fixing this needs a chown inside the user namespace, or idmapped mounts.

Other gaps (GAP_ANALYSIS):

- supervision covers detached runs only, has no reboot persistence, and Compose has no `service_healthy`;
- seccomp profile files, AppArmor and SELinux, devices, sysctls and `--init` are missing.

The dashboard now points at volumes and mount options.

PR #110 now holds 11 commits across many features. Strongly consider the manual Linux checks above and merging it before starting the next item in a fresh PR.

Registry follow-ups:

- cross-repository manifest lists;
- whole indexes under one local reference;
- `manifest inspect --verbose`;
- identity tokens and storing logins through helpers.
