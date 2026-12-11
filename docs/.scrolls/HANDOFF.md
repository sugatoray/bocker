# HANDOFF.md — Change of Guard

- Within this experiment, Bocker 0.3.0 lives in `src/packages/bocker/` on `codex/add_bocker`. The package is `@sugatoray-ai/bocker`.
- Cargo discovers the Rust integration tests through explicit targets for `tests/packages/bocker/`. The shell runtime workflows live beside those tests.
- Build the bundled Linux binaries from the package directory before running `npm pack`. The package README documents the supported platform and command subset.
