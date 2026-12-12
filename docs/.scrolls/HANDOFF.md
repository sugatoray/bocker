# HANDOFF.md — Change of Guard

## Current state

`cp` transfers files, directories, and tar streams between the host and the stored container filesystem. `export` archives that filesystem to stdout or a file, including writable changes and excluding external mounts. `diff` reports changes against the original image even after a tag moves. See the [package instructions](../../src/packages/bocker/README.md#work-with-containers).

## Verification

- All 69 Rust tests pass. All three commands failed their CLI tests before implementation. The Linux guest matched Docker’s seven diff entries after adding nested files, touching a file and removing a directory in Alpine.
- Linux guest tests copied to and from running and stopped containers. A separate guest exported a running container with a bind mount, checked that host mount contents were absent, imported the archive, and ran an assertion from the recovered image.
- A disposable Docker container confirmed directory, symlink, and hard-link semantics for copy.

## Open work

Continue the Docker parity goal with commit and checkpoint workflows. See the [checklist](PLAN.md).
