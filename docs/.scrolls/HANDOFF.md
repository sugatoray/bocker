# HANDOFF.md — Change of Guard

## Current state

`cp` and `container cp` copy files and directories between the host and a container's stored root filesystem. They support symlinks, hard links, and tar on stdin or stdout. Copies use a confined Linux filesystem view. Live mounts and extended archive metadata are tracked separately. [Package instructions](../../src/packages/bocker/README.md#work-with-containers)

## Verification

- The new command and hard-link behavior failed in Red. Four container file tests pass after implementation.
- A Linux guest with the bundled runtime verified copying files and tar streams to a running container, copying back through a container-relative absolute symlink, and copying from a stopped container.
- A disposable Docker container confirmed directory, symlink, and hard-link semantics used by the regression cases.

## Open work

Continue the Docker parity goal with filesystem export. See the [checklist](PLAN.md).
