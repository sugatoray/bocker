# HANDOFF.md — Change of Guard

## Current state

Slices 1 and 2 of the three container-configuration slices are done:

1. Health checks and restart policies (commit `d382133`; details in SPEC).
2. Resource limits and security flags (this commit).
3. `--user` and groups (next).

Slice 2 lives in `src/packages/bocker/src/containers/runtime_options.rs`:

- `Resources` (clap args) covers `-m`/`--memory`, `--memory-reservation`, `--memory-swap`, `--cpus`, `-c`/`--cpu-shares`, `--cpu-period`, `--cpu-quota`, `--cpuset-cpus`, `--cpuset-mems` and `--pids-limit`.
  - `apply()` merges the values into an OCI `linux.resources` object and runs Docker's checks with Docker's messages:
    - 6 MB memory minimum;
    - swap requires a memory limit and must not be below it;
    - reservation must not exceed the limit;
    - `--cpus` conflicts with period/quota, and is capped at the host CPU count;
    - cpuset list format.
  - A pids limit of 0 or less removes the limit.
- `RuntimeOptions` adds `--ulimit`, `--shm-size`, `--cap-add`, `--cap-drop`, `--privileged` and `--security-opt`. It is flattened into `Create`, and `make_spec` ends with `options.runtime.apply(&mut spec)`.
  - `--security-opt` accepts `no-new-privileges[=|:true|false]` and `seccomp[=|:]unconfined`.
  - The default capability set stays empty. With `--cap-add ALL`, then `--cap-drop`, then the other adds, the result follows Docker's order.
  - `--privileged` grants all 41 capabilities, drops seccomp, empties the masked and read-only paths, and turns off no-new-privileges.
- `read_only` is `#[arg(skip)]` in `RuntimeOptions`. The `create` and `run` actions declare `--read-only` themselves, because `workspace --read-only` already means a read-only workspace mount.
- The top-level create variant is now `Action::CreateContainer` with `#[command(name = "create")]`; see WISDOM.
- `update` and `container update` (`containers::Update`, `Store::update`):
  - merge resources into the stored `config.json`;
  - for a running or paused container, first run `youki update -r <file> <key>`;
  - change `restart_policy` in `container.json`;
  - require at least one flag.
- Compose services accept `mem_limit`, `cpus`, `pids_limit`, `read_only`, `cap_add`, `cap_drop`, `privileged` and `security_opt`, and `compose config` validates them.

Decision for the user to revisit: Bocker kept its stricter defaults instead of Docker's default capability set and `noNewPrivileges: false`.

## Verification

- Red/Green: three features tests failed first:
  - limits and security in the spec;
  - privileged and capability rules;
  - validation errors.

  The update lifecycle test and the Compose test also failed first. A defaults regression test passed throughout. All of them pass now.
- The lifecycle fixture gained `update`. See MAINTAINERS.
- Full suite under umask 022 as a non-root user: 30 of 31 standalone (the rust-version test needs root's cargo), 10 container_files, 21 features, 61 lifecycle, 12 local_registry, 3 oci_archive and 10 registry_push. Clippy shows only the three earlier warnings.
- Not verified with the bundled runtime or delegated cgroups. On a Linux guest, check:
  - `bocker run --rm -m 64m alpine cat /sys/fs/cgroup/memory.max`;
  - `bocker update --pids-limit 20` on a running container;
  - `bocker run --rm --cap-add NET_BIND_SERVICE alpine grep Cap /proc/self/status`.

## Open work

Next is slice 3: `--user`, `--group-add` and image `USER`, with Red/Green TDD and then `/scrolls-update`. Today the spec maps one host ID to container root, and `make_spec` rejects image users other than root. Other users need subordinate ID ranges from `/etc/subuid` and `/etc/subgid` through `newuidmap` and `newgidmap`.

Supervision, limit and security gaps are listed in GAP_ANALYSIS.

PR #110 keeps growing. Consider merging it after the manual Linux checks.

Registry follow-ups:

- cross-repository manifest lists;
- whole indexes under one local reference;
- `manifest inspect --verbose`;
- identity tokens and storing logins through helpers.
