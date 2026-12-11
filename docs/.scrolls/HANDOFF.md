# HANDOFF.md — Change of Guard

## Current state

Bocker Registry supports authenticated tag deletion in the dashboard and OCI Distribution API. Dashboard deletion checks that the tag still points to the manifest shown when the user confirmed. Run `bocker registry gc --dry-run` to see reclaimable files and bytes, or `bocker registry gc` to remove them. Both commands use the same `BOCKER_HOME` as the server and require the server to be stopped. Garbage collection keeps all content reachable from tags, including child manifests in indexes, and preserves unfinished uploads. See the [package instructions](../../src/packages/bocker/README.md#delete-tags-and-reclaim-storage).

## Verification

- Three Rust regressions and the Chromium dashboard journey failed before implementation. All 45 Rust tests now pass. Coverage includes cross-repository layer sharing, digest pulls, resumed uploads, and stopping a sweep when a tagged manifest is corrupt.
- Built the static Linux x86-64 binary, packed and installed the npm tarball offline, and ran the Chromium dashboard test against the installed command. It canceled and confirmed tag deletion, then checked that the dry-run byte estimate matched actual cleanup.
- The earlier local registry interop check used Skopeo 1.20.0 in both directions with Alpine and verified the image config digest across clients.

## Open work

Registry TLS for network sharing and per-repository permissions remain open. See the [checklist](PLAN.md) and [known gaps](GAP_ANALYSIS.md).
