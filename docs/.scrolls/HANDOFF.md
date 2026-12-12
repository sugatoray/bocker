# HANDOFF.md — Change of Guard

## Current state

`rename` atomically updates a container name and allows immediate reuse of the old name. Container references accept names, full IDs and unique prefixes. Older stores derive an ID from the existing record. Preserve that ID when updating metadata. Runtime processes and the internal monitor use the original bundle key.

## Verification

- All 85 Rust tests passed. The three rename tests failed before implementation and now cover running containers, legacy records, conflicts and automatic cleanup by ID.
- The [Linux guest test](../../tests/packages/bocker/identity.sh) started a rootless Alpine workload by short ID and renamed it, pruned a replacement with its original name and verified exec, file copy, logs, stop, exit status and removal by ID.
- The [dashboard](../feature-dashboard.html) matches the checklist and inventory.

## Open work

Continue the [parity checklist](PLAN.md) with prune reporting and the remaining lifecycle gaps.
