# HANDOFF.md — Change of Guard

## Current state

Local image management supports listing filters and table, JSON, and Go-template output, batch removal, and `image prune`. Prune defaults to unused untagged images, supports `--all` and `--force`, and filters by age or label. It preserves image IDs in container records and layers referenced by remaining images. See the [package instructions](../../src/packages/bocker/README.md#refer-to-a-local-image).

## Verification

- Each of listing, batch removal, and pruning had a failing CLI regression before implementation. All 53 Rust tests pass.
- Prune tests cover confirmation, `--all`, age and label filters, unused configs and layers, and keeping shared layers and images referenced by an inactive container.

## Open work

Container restart is the next gap in the Docker parity goal. See the [checklist](PLAN.md).
