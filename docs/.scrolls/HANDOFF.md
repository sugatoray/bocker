# HANDOFF.md — Change of Guard

## Current state

Local image listing supports filters and table, JSON, and Go-template output. `rmi` and `image rm` accept several tags or IDs per call, preserve shared content, and return an error while applying valid requests when other references fail. See the [package instructions](../../src/packages/bocker/README.md#refer-to-a-local-image).

## Verification

The batch tests failed on the old one-argument parser. All 28 standalone Rust tests now pass, including a mixed valid/unknown batch, both removal aliases, and container creation from a retained shared layer.

## Open work

Implement local `image prune` next. Use the saved container records to protect image IDs and the shared content cleanup to reclaim bytes. See the [checklist](PLAN.md).
