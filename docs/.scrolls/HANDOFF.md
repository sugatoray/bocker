# HANDOFF.md — Change of Guard

## Current state

Bocker can pause and resume one or more containers with a delegated cgroup freezer. Paused workloads stay visible in `ps`. Stop and restart thaw them first. A commit preserves any existing pause. See the [package instructions](../../src/packages/bocker/README.md#work-with-containers).

## Verification

- All 74 Rust tests pass. Two CLI tests failed before implementation and now cover aliases, batch errors, state checks and stopping a paused workload.
- In a Linux guest with delegated cgroup v2, [pause.sh](../../tests/packages/bocker/pause.sh) confirmed a periodic writer stopped during pause, resumed after unpause, and could be stopped while paused.
- The preceding snapshot verification covered Docker loading and running a Bocker commit, a rootless guest committing live and stopped workloads, and an offline npm install. An undelegated guest cannot freeze containers.

## Open work

Continue the [parity checklist](PLAN.md) with environment files and the remaining lifecycle and runtime options.
