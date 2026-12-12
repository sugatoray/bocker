# HANDOFF.md — Change of Guard

## Current state

`cp` transfers files, directories, and tar streams between the host and the stored container filesystem. `export` archives that filesystem to stdout or a file, including writable changes and excluding external mounts. See the [package instructions](../../src/packages/bocker/README.md#work-with-containers).

## Verification

- Both features failed their CLI tests before implementation. All 67 Rust tests pass.
- Linux guest tests copied to and from running and stopped containers. A separate guest exported a running container with a bind mount, checked that host mount contents were absent, imported the archive, and ran an assertion from the recovered image.
- A disposable Docker container confirmed directory, symlink, and hard-link semantics for copy.

## Open work

Continue the Docker parity goal with filesystem diff and commit. See the [checklist](PLAN.md).
