# HANDOFF.md — Change of Guard

## Current state

`cp` transfers files, directories, and tar streams between the host and the stored container filesystem. `export` archives that filesystem to stdout or a file, including writable changes and excluding external mounts. `diff` reports changes against the original image even after a tag moves. `commit` adds an OCI layer while retaining container settings. See the [package instructions](../../src/packages/bocker/README.md#work-with-containers).

## Verification

- All 72 Rust tests pass. The four commands failed their CLI tests before implementation. The offline npm package passed a copy, diff, commit, create and export smoke test. The Linux guest matched Docker’s seven diff entries after adding nested files, touching a file and removing a directory in Alpine.
- Linux guest tests copied to and from running and stopped containers. A separate guest exported a running container with a bind mount, checked that host mount contents were absent, imported the archive, and ran an assertion from the recovered image.
- A disposable Docker container confirmed directory, symlink, and hard-link semantics for copy.
- Docker loaded a Bocker snapshot and verified additions, deletions and environment changes. A Linux guest with delegated cgroup v2 verified live, default paused and stopped commits, and excluded bind contents. Without delegation the freezer was unavailable and the default commit returned an error.

## Open work

Continue the Docker parity goal with pause and unpause, then the remaining lifecycle and checkpoint workflows. See the [checklist](PLAN.md).
