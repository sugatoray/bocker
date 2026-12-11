# HANDOFF.md — Change of Guard

## Current state

The `codex/add_bocker` branch now supports registry login, logout, authenticated pulls, and single-platform OCI push. Login saves credentials by registry origin. Push reads the same OCI manifest and blob data used by archive export. See the [feature inventory](../../meta/FEATURES.md) and [Docker CLI comparison](../docker-cli-parity.md).

## Verification

- Four new registry tests failed before implementation. All 39 Rust tests pass. The registry fixtures verify Basic and Bearer authentication, private pulls, logout, retry reuse of uploaded blobs, publish ordering, and rejection of a different upload origin.
- The offline npm package supplied the binary for a round trip against authenticated Docker Distribution 2.8.3. Bocker pushed Alpine, pulled it into a clean store with the original image ID, and created a container from it. Skopeo 1.20.0 copied the pushed image with digests preserved.

## Open work

Docker credential helpers, explicit platform selection for registry pull, and multi-platform index publishing remain open. See the [checklist](PLAN.md) and [known gaps](GAP_ANALYSIS.md).
