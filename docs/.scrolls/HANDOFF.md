# HANDOFF.md — Change of Guard

## Current state

The `codex/add_bocker` branch now supports local filesystem image import and OCI image history. The package and mirrored test tree are both inside this experiment. See the [feature inventory](../../meta/FEATURES.md), [Docker CLI comparison](../docker-cli-parity.md), and [prioritized checklist](PLAN.md).

## Verification

- The five new Rust cases failed before implementation. They cover file and streamed gzip import, invalid archives and preservation of existing tags, history order and formats, and incomplete metadata. The split gzip signature and history size rounding checks also failed before their fixes. All 20 Rust tests pass.
- The Linux VM acceptance check failed on the old binary. The release binary imported an Alpine root filesystem and ran a command from it in the engine-free guest, then passed the rest of the lifecycle suite.
- Bocker and Docker reported the same full JSON history for the Alpine fixture in both raw and human-readable modes. An offline npm install passed a Zstandard stdin import, container creation, and history smoke check.

## Open work

Next is canonical image reference resolution and short image IDs. Release packaging targets Linux x86-64. See [GAP_ANALYSIS.md](GAP_ANALYSIS.md) for compatibility limits and the [package README](../../src/packages/bocker/README.md#build-and-test) for build and test commands.
