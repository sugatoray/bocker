# HANDOFF.md — Change of Guard

## Current state

Container references accept names, full IDs and unique prefixes. Use the immutable bundle key for runtime and monitor operations. Rename releases the public name immediately. Batch start, stop and removal continue after individual failures. Stop and restart use command overrides, container defaults and image StopSignal in that order.

## Verification

- All 96 Rust tests passed. Both stats tests initially failed on the missing command. The [stats guest](../../tests/packages/bocker/stats.sh) reported two threads while running and zero after exit. New stop tests first failed on unexpected TERM and unsupported STOPSIGNAL. Docker and the [rootless guest](../../tests/packages/bocker/stop_signal.sh) both returned exit 42 from a SIGUSR1 trap.
- Guest checks covered identity, rename, batch operations, prune accounting and top. Direct Docker top comparison is pending because host runc could not locate the workload cgroup.
- The [dashboard](../feature-dashboard.html) matches the checklist and inventory.

## Open work

Continue the [parity checklist](PLAN.md) with grouped aliases, batch wait and attachment.
