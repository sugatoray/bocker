# HANDOFF.md — Change of Guard

## Current state

The `codex/add_bocker` branch adds `--pull` policies, image tagging and aliases, and Docker archive export on top of Bocker 0.3.0. The package and test trees remain within this experiment. The [Docker CLI comparison](../docker-cli-parity.md) records the baseline and [PLAN.md](PLAN.md) tracks the remaining commands and behaviors.

## Verification

- Red/Green tests cover pull policy, tag retention, archive round trips, older stores, and output-file preservation on save failure.
- Docker loaded and ran an archive Bocker pulled and exported from Alpine. The image ID matched. The Linux VM passed the lifecycle suite, including a run with `--pull=never`, and the offline npm install passed a load/tag/save/create smoke test.

## Open work

Release packaging targets Linux x86-64. See [GAP_ANALYSIS.md](GAP_ANALYSIS.md) for compatibility limits and the [package README](../../src/packages/bocker/README.md#build-and-test) for build and test commands.
