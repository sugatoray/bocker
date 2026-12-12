# HANDOFF.md — Change of Guard

## Current state

Detached executions keep stdout and stderr apart. The monitor pipes the runtime's output and appends Docker-style multiplexed frames to `output.frames`. `logs` and `attach` write each frame to the matching client stream, and a container started by an older release replays its raw `output.log` as stdout first. TTY workloads produce one stream, as in Docker.

TTY clients resize the workload terminal. `attach`, foreground `run -it` and `start -ai` apply the client window size on connect and after each SIGWINCH. They open `/proc/PID/fd/0` and apply `TIOCSWINSZ`, so no runtime control channel is needed. Failed resizes are ignored, as in Docker.

Two test fixes landed first. The feature tests no longer depend on umask 077, and the manifest declares `rust-version = "1.98.1"`, with a test that compares it against the locked dependencies.

## Verification

- Red/Green: four new lifecycle tests failed before the change, with combined output and an unchanged 24x80 window. They pass now. A unit test covers a follower that starts while a frame is half-written. A new lifecycle test covers legacy `output.log` replay.
- The full suite passes under umask 022 as a non-root user: 31 standalone, 10 container_files, 7 features, 48 lifecycle, 9 local_registry, 3 oci_archive, 4 registry_push and 1 unit test. Lifecycle passed three more runs. The Node launcher tests pass.
- In the Cloud container, run tests as a regular user: Bocker refuses root. Unset an `SSL_CERT_FILE` that the test user cannot read; otherwise the HTTPS test fails with a different rustls error. The rust-version test needs a `cargo` that the test user can run.
- Not verified against the bundled runtime: the Cloud host blocks namespace mounts. On a Linux guest, check that `bocker attach` on an Alpine shell follows a terminal resize (`stty size`), and that `bocker logs` separates `sh -c 'echo out; echo err >&2'`.

## Open work

Continue the [parity checklist](PLAN.md) with foreground detach keys and additional signal forwarding. Direct Docker top comparison still requires a host with working runtime cgroups.
