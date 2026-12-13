# HANDOFF.md — Change of Guard

## Current state

Health checks and restart policies are done. This is slice 1 of the three container-configuration slices the user asked for in one go: (1) health and restart, (2) resource limits and security flags, (3) `--user` and groups. Each slice ends with a scrolls update and a commit.

Code lives in `src/packages/bocker/src/containers/supervision.rs`:

- `RestartPolicy` parses `no|on-failure[:MAX]|always|unless-stopped`. It stores the canonical string in `container.json` as `restart_policy`, or nothing for `no`.
- `HealthOptions` holds the `--health-*` and `--no-healthcheck` flags, flattened into `Create`. A hidden `test` list carries Compose's list form. `healthcheck()` merges the options over the image `Healthcheck` and stores the result in `container.json` as `healthcheck`.
- The detached monitor (`execution.rs::monitor_runtime`) runs `watch_health` on a thread while the runtime runs. After the exit code is written, it calls `restart_after_exit`.
- Health state is in `<bundle>/health.json`: status, failing streak, and the last 5 results with up to 4 KiB of output each. Checks run through `youki exec` with output in a temp file. A timed-out check records exit code -1.
- Restart state is in `<bundle>/restart.json`, holding the count and the last delay. The backoff starts at 100 ms, doubles, and caps at 60 s. It resets after a run of 10 s or more.
- A restart re-enters `start_locked` from the old monitor while holding the operation lock. It is skipped if `current-execution` changed.
- `stop`, `rm -f`, and `kill` with SIGKILL or the stop signal write `stopped-by-user`, then briefly take `restart.lock` (see WISDOM). A manual `start` or `restart` clears the marker and the count (`supervision::reset`).
- `inspect` adds `restart_count` and `health`. `ps` appends `(health: starting)`, `(healthy)` or `(unhealthy)` to `running`.
- `run --rm --restart …` is refused with "conflicting options: --restart and --rm".
- `bocker build` now accepts `HEALTHCHECK`, reusing `image_config::healthcheck`.
- Compose services accept `restart` and `healthcheck` (`test`, `interval`, `timeout`, `retries`, `start_period`, `disable`), and `compose config` validates them.

`Store` is now `Clone`, so the health thread can own a copy.

## Verification

- Red/Green: seven lifecycle tests failed first:
  - on-failure retry limit and reset;
  - always until stop;
  - no policy;
  - restart validation;
  - health status;
  - start period and timeout;
  - image health check merge, disable and validation.

  One features test for Compose `restart` and `healthcheck` also failed first. All of them pass, and the lifecycle subset passed three runs in a row.
- The lifecycle fixture gained an `exec` command. See MAINTAINERS for how tests steer it.
- Full suite under umask 022 as a non-root user: 30 of 31 standalone (the rust-version test fails only because the test user cannot run cargo; it passes as root), 10 container_files, 16 features, 60 lifecycle, 12 local_registry, 3 oci_archive and 10 registry_push. Clippy shows only the three earlier warnings.
- Not verified with the bundled runtime: the Cloud host blocks namespace mounts. On a Linux guest, check:
  - `bocker run -d --restart on-failure:2 alpine false` restarts twice.
  - `bocker run -d --health-cmd true --health-interval 2s alpine sleep 60` becomes healthy in `ps`.

## Open work

Next: slice 2, resource limits and security flags, then slice 3, `--user` and groups. Both follow Red/Green TDD and end with `/scrolls-update`.

Supervision gaps are listed in GAP_ANALYSIS:

- foreground runs without a TTY are neither restarted nor checked;
- nothing restarts containers after a reboot;
- Compose `service_healthy` dependencies are unsupported.

PR #110 keeps growing. Consider merging it after the manual Linux checks.

Registry follow-ups:

- cross-repository manifest lists;
- whole indexes under one local reference;
- `manifest inspect --verbose`;
- identity tokens and storing logins through helpers.
