# HANDOFF.md — Change of Guard

## Current state

Container references accept names, full IDs and unique prefixes. Older stores derive an ID from the existing record. Preserve that ID when updating metadata. Runtime processes and the internal monitor use the original bundle key.

## Verification

- Two new identity tests failed on missing IDs. All 82 Rust tests passed after implementation.
- The [Linux guest test](../../tests/packages/bocker/identity.sh) started a rootless Alpine workload by short ID and verified exec, file copy, logs, stop, exit status and removal by ID.
- The [dashboard](../feature-dashboard.html) matches the checklist and inventory.

## Open work

Continue the [parity checklist](PLAN.md) with rename and the remaining lifecycle gaps.
