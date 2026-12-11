# HANDOFF.md — Change of Guard

## Current state

The `codex/add_bocker` branch now supports HTTP(S) imports, repeatable config changes, explicit Linux platform metadata, and history platform selection and templates. Builds record step history with a separate row for the single stored filesystem snapshot. See the [feature inventory](../../meta/FEATURES.md) and [Docker CLI comparison](../docker-cli-parity.md).

## Verification

- Six new Rust cases failed before implementation. A subsequent working-directory test reproduced the VM's startup failure with a new `WORKDIR`. All 32 Rust tests pass.
- The static release binary ran the imported default command and environment from the new working directory in the engine-free Linux guest. Existing lifecycle, build, TCP publishing, and Compose workflows passed.
- Import config and platform metadata matched Docker 29.9.2 on the comparison fixture. Four Alpine history templates matched Docker, and the offline npm installation passed an import, creation, and history smoke test.

## Open work

The remaining [checklist](PLAN.md) starts with image filters, formatting, batch removal, and pruning. Imported health checks, volumes, and stop signals are currently preserved as image metadata. See [known gaps](GAP_ANALYSIS.md) for runtime limits.
