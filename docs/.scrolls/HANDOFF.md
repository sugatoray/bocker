# HANDOFF.md — Change of Guard

## Current state

The `codex/add_bocker` branch now loads native OCI image-layout archives and exports them with `save --format oci`. It verifies blob sizes and digests and checks uncompressed layer digests before registering the selected images. Docker archives remain the default export. See the [feature inventory](../../meta/FEATURES.md) and [Docker CLI comparison](../docker-cli-parity.md).

## Verification

- The three OCI archive regressions failed before implementation. All 35 Rust tests pass, including platform selection, digest and size mismatch rejection, and preservation of existing tags after corruption.
- The old release failed to load the Skopeo archive in the Linux VM. The rebuilt release ran Alpine from both the Skopeo archive and a Bocker export in the engine-free guest.
- Skopeo 1.20 independently copied the Bocker export with preserved digests. The offline npm install loaded, saved, and reloaded the archive with the same image ID.

## Open work

Registry push and retaining whole multi-platform indexes under a single reference remain open. See the [checklist](PLAN.md) and [known gaps](GAP_ANALYSIS.md).
