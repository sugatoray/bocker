# HANDOFF.md — Change of Guard

## Current state

Detached containers use the runtime's foreground PTY relay under the monitor. The interactive setting is saved in container metadata. Every detached interactive launch gets a fresh private FIFO. Attach follows new combined output for the current execution.

## Verification

- Detached launch and batch restart tests first failed on the old TTY restrictions. All 102 Rust tests now pass. Docker kept terminal stdin across run, start and restart. The [rootless guest](../../tests/packages/bocker/tty.sh) verified stdin and stdout were terminals, relayed input and returned exit 0 on all three launches.
- The [dashboard](../feature-dashboard.html) matches the checklist and inventory.

## Open work

Continue the [parity checklist](PLAN.md) with raw terminal input and detach keys. Direct Docker top comparison still requires a host with working runtime cgroups.
