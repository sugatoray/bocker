# HANDOFF.md — Change of Guard

## Current state

The `codex/add_bocker` branch now resolves Docker Hub aliases, default tags, full IDs, and unique ID prefixes across local image commands, container creation, builds, and Compose. Existing tag keys remain addressable. See the [feature inventory](../../meta/FEATURES.md), [Docker CLI comparison](../docker-cli-parity.md), and [prioritized checklist](PLAN.md).

## Verification

- All six new Rust cases failed before implementation. All 26 Rust tests pass with coverage for legacy tags, alias retagging, shortened IDs, ambiguous prefixes, and local builds from aliases.
- The old binary failed to resolve the Alpine alias in the Linux VM. The release binary passed the full runtime, build, port publishing, and Compose workflows. It resolved the Alpine alias and ran the imported filesystem by short ID in the guest.
- An offline npm install matched Docker 29.9.2 on nine Alpine reference lookups and the saved archive tag.

## Open work

Next are the remaining import and history options. Release packaging targets Linux x86-64. See [GAP_ANALYSIS.md](GAP_ANALYSIS.md) for compatibility limits and the [package README](../../src/packages/bocker/README.md#build-and-test) for build and test commands.
