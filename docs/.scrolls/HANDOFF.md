# HANDOFF.md — Change of Guard

## Current state

Use immutable container IDs for public references and the original bundle key for runtime operations. Rename releases the public name immediately. Batch operations retain successful results on partial failure. Stats prefers dedicated cgroup v2 counters and falls back to live processes.

Detached non-TTY launches now record an execution marker. Interactive launches use a private FIFO in that execution directory. Attach starts at the end of the combined log, follows the selected execution and can forward six signals. A detached execution started by an older binary needs a new start before attachment.

## Verification

- All 101 Rust tests passed. Three attachment tests first failed on the missing command. Two Node tests first saw launcher termination by SIGUSR2 and now pass with exit code 42.
- The [rootless Alpine guest](../../tests/packages/bocker/attach.sh) accepted input and returned only new output. The [stats guest](../../tests/packages/bocker/stats.sh) counted two threads while running and zero after exit. Docker and the [stop guest](../../tests/packages/bocker/stop_signal.sh) both returned 42 from a SIGUSR1 trap.
- Guest checks also covered identity, rename, batch operations, prune accounting and top. Direct Docker top comparison remains pending because host runc could not locate the workload cgroup.
- The Linux x64 musl build passed an offline npm pack and install check, including streaming stats, grouped aliases and rejection of attach to an inactive container.
- The [dashboard](../feature-dashboard.html) matches the checklist and inventory.

## Open work

Continue the [parity checklist](PLAN.md) with detached TTY handling, detach keys and separate streams. Keep terminal ownership with a persistent monitor across client sessions.
