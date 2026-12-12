# HANDOFF.md — Change of Guard

## Current state

Local image listing, batch removal, and pruning are implemented. Containers support non-TTY restart, detached log following, custom signaling, and `wait`. A monitor keeps the detached workload's exit code, and a waiting command tracks the execution it started watching across a restart. Stopped containers started before this change need a new launch before they have a recorded exit code. [Package instructions](../../src/packages/bocker/README.md#work-with-containers)

## Verification

- Each completed gap had a failing CLI test before implementation. All 61 Rust tests now pass, including exit status for attached and detached starts and a failed-launch regression.
- Linux guests with the bundled runtime verified exit codes for attached, detached, and signaled workloads. The runtime, Dockerfile build, published TCP port, and Compose workflows passed after adding the detached monitor.
- Rebuilt the static Linux x86-64 command and verified the new commands and included changelog from an offline npm tarball install.

## Open work

The Docker parity goal remains active. Continue with container file copy and the remaining lifecycle work in the [checklist](PLAN.md). Use Red/Green TDD and run the Scrolls update after each gap.
