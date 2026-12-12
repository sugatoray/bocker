# HANDOFF.md — Change of Guard

## Current state

Local image listing has filters and formatters. Batch image removal and prune preserve content used by remaining images, and prune protects image IDs recorded by containers. Non-TTY containers support in-place restart with a custom signal and timeout. Detached logs support follow. `kill` sends default SIGKILL or a named or numeric signal to one or more running containers. [Package instructions](../../src/packages/bocker/README.md#work-with-containers)

## Verification

- Each completed gap first failed a CLI test. All 59 Rust tests pass after adding container signaling. The tests cover invalid signals and continuing past unavailable batch targets.
- Disposable Linux guests verified image protection for a stopped container, non-TTY restart with writable filesystem and log preservation, log-follow completion after natural exit, and SIGUSR1 delivery followed by SIGKILL. The local image commands also passed an offline npm install smoke test.

## Open work

The Docker parity goal is active. Implement `wait` next. Youki's detached run returns before the workload ends, so Bocker needs to retain and publish the workload's exit status. Keep the runtime smoke tests and run the Scrolls update after each remaining gap. See the [checklist](PLAN.md).
