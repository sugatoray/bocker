# HANDOFF.md — Change of Guard

## Current state

`images`, `image ls`, and `image list` select repositories and tags and filter by reference, label, dangling status, or creation order. They support table, newline-delimited JSON, Go templates, quiet IDs, and full IDs. The plain reference-and-ID table supports existing scripts. See the [package instructions](../../src/packages/bocker/README.md#refer-to-a-local-image).

## Verification

The listing regression failed on the missing filter flag. All 26 standalone tests passed after implementation, including history formatting tests. Docker CLI helped verify supported filter names, repository matching, and formatter fields.

## Open work

Continue the Docker parity goal with batch image removal and local pruning. Run the Scrolls update after each gap. See the [checklist](PLAN.md).
