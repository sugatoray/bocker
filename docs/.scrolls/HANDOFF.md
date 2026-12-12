# HANDOFF.md — Change of Guard

## Current state

The detached monitor keeps the runtime's foreground PTY relay alive. Interactive input persists as a container setting with a new FIFO on each start. Attach restores terminal settings after the default Ctrl+P, Ctrl+Q sequence or a custom sequence. Client status 1 means an escape was read when accompanied by the matching diagnostic. Use wait for the workload status.

## Verification

- [The launch guest](../../tests/packages/bocker/tty.sh) verified terminal input, output and exit status on run, start and restart. Docker also retained interactive terminal stdin on all three launches.
- [The Docker reference](../../tests/packages/bocker/terminal_reference.py) and [the Bocker guest](../../tests/packages/bocker/detach.sh) received one line from three clients, with two disconnects and final exit 0. The lifecycle tests cover split key sequences, non-TTY bytes, invalid keys and client terminal restoration.
- A deterministic test reproduced a startup failure when the PID appeared during a status poll. Rechecking final state after the monitor exits fixed it. All 106 Rust tests passed, including 43 parallel lifecycle tests, and the three affected cases passed three more runs.
- The dashboard matches the checklist and inventory. Both Node launcher tests passed.

## Open work

Continue the [parity checklist](PLAN.md) with separate streams and terminal resizing. Direct Docker top comparison still requires a host with working runtime cgroups. The latest retry failed when runc tried to read a missing cgroup.
