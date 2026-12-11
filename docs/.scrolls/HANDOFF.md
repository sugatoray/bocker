# HANDOFF.md — Change of Guard

## Current state

The `codex/add_bocker` branch bundles a persistent loopback OCI registry and web dashboard. Run `bocker registry serve` on port `5000` by default or set `BOCKER_REGISTRY_PORT`. Create local accounts with `registry user add --password-stdin`. See the [feature inventory](../../meta/FEATURES.md) and [package instructions](../../src/packages/bocker/README.md#run-a-local-registry).

## Verification

- The backend regressions failed before the registry command was implemented. The dashboard API and browser journey failed before the UI was added. All 42 Rust tests pass.
- Tests verify authentication, persistence across a restart, port selection through the shell, upload offset and digest validation, and visibility of pushed image metadata in the dashboard.
- The offline npm package started the registry on port `5093`. Skopeo 1.20.0 pushed Alpine to it and read a Bocker push with the same image config digest. Chromium verified sign-in, searching, image metadata, and copying pull commands.

## Open work

Registry TLS for network sharing, repository-scoped permissions, and garbage collection remain open. See the [checklist](PLAN.md) and [known gaps](GAP_ANALYSIS.md).
