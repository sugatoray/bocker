# HANDOFF.md — Change of Guard

## Current state

The [offline dashboard](../feature-dashboard.html) shows checklist progress, the feature inventory and known limits. See [maintenance instructions](../../meta/MAINTAINERS.md#docker-compatibility-and-tests) for refreshing it.

`container prune` selects stopped and never-started containers by creation time and labels. It asks for confirmation unless forced. It reports names and an estimate of allocated bundle space. The [Docker comparison](../docker-cli-parity.md) tracks the remaining output differences.

## Verification

- Dashboard data matches 42 checklist items, 44 inventory entries and the gap analysis. Offline Chromium tests covered search, filtering, expansion and CSV export at five widths from 320 to 1380 pixels.

- Both prune tests failed before implementation. All 80 Rust tests pass, including confirmation, invalid filters, age and label selection, and preserving running and paused workloads. A disposable Docker comparison confirmed that prune selects both stopped and never-started containers.
- Packed and installed the Linux x86-64 npm tarball offline. In a delegated rootless Linux guest, [prune.sh](../../tests/packages/bocker/prune.sh) verified the installed binary kept a paused workload, removed matching stopped containers, and ran the resulting image again after pruning.
- The environment and label tests cover file precedence and literal values. Docker skips bare keys in label files and accepts them on the command line. A Linux guest matched Docker’s environment-file output.
- In a Linux guest with delegated cgroup v2, [pause.sh](../../tests/packages/bocker/pause.sh) verified that a periodic writer stopped and resumed. Docker also loaded and ran an image committed by Bocker.

## Open work

Continue the [parity checklist](PLAN.md) with stable container identity, rename, and the remaining lifecycle and runtime gaps. Keep legacy container records readable.
