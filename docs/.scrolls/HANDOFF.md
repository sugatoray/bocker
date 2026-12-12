# HANDOFF.md — Change of Guard

## Current state

Detached containers use the runtime's foreground PTY relay under the monitor. The interactive setting is saved in container metadata. Every detached interactive launch gets a fresh private FIFO. Attach follows new combined output for the current execution.

## Verification

- Detached launch and batch restart tests first failed on the old TTY restrictions. All 102 Rust tests passed for the launch changes. Docker kept terminal stdin across run, start and restart. The [rootless guest](../../tests/packages/bocker/tty.sh) verified stdin and stdout were terminals, relayed input and returned exit 0 on all three launches.
- Three new tests first failed on missing detach keys and client terminal setup. The full 105-test suite passed before aligning the client exit status with Docker. All 42 lifecycle tests including the new status checks passed serially. Parallel execution exposed a separate startup race under investigation.
- The [Docker reference](../../tests/packages/bocker/terminal_reference.py) returned 1 on each detach and 0 on workload completion. The guest received one line of input from three successive clients.
- The [dashboard](../feature-dashboard.html) matches the checklist and inventory.

## Open work

Continue the [parity checklist](PLAN.md) with separate streams and terminal resizing. Direct Docker top comparison still requires a host with working runtime cgroups.
