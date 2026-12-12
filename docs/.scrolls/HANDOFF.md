# HANDOFF.md — Change of Guard

## Current state

Start, stop and removal handle lists and partial errors. Prune now reports full container IDs and counts file changes against the original image, with an unknown total if the image is missing. `rename` atomically updates a container name and allows immediate reuse of the old name. Container references accept names, full IDs and unique prefixes. Older stores derive an ID from the existing record. Preserve that ID when updating metadata. Runtime processes and the internal monitor use the original bundle key.

## Verification

- All 92 Rust tests passed. Batch tests failed on missing aliases and a busy attached workload. [The guest](../../tests/packages/bocker/batch.sh) verified continued execution after an invalid name and forced removal. The new top tests failed before implementation. [The guest](../../tests/packages/bocker/top.sh) showed only the expected shell and sleep processes. Docker top failed on this host because runc could not find the container cgroup, so direct parity verification is pending. Both Docker and [the rootless guest](../../tests/packages/bocker/prune_size.sh) reported 5B for a five-byte addition with a hard link and a deletion. The three rename tests failed before implementation and now cover running containers, legacy records, conflicts and automatic cleanup by ID.
- The [Linux guest test](../../tests/packages/bocker/identity.sh) started a rootless Alpine workload by short ID and renamed it, pruned a replacement with its original name and verified exec, file copy, logs, stop, exit status and removal by ID.
- The [dashboard](../feature-dashboard.html) matches the checklist and inventory.

## Open work

Continue the [parity checklist](PLAN.md) with custom stop signals and the remaining lifecycle gaps.
