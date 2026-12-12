# HANDOFF.md — Change of Guard

## Current state

`logs --follow` streams stored and newly written output from detached containers until they stop. Non-TTY containers can restart in place, including requests with several names, a stop signal, or a timeout. Local image listing, batch removal, and pruning are implemented. [Package instructions](../../src/packages/bocker/README.md#work-with-containers)

## Verification

- The log follow regression failed on the missing flag. All 57 Rust tests pass, including streaming appended output and the final drain on exit.
- The bundled runtime in a disposable Linux VM streamed an Alpine workload's two output lines and exited on natural container shutdown. A separate VM check confirmed in-place restart and filesystem persistence.
- The local image work passed the offline npm install smoke check and protected a stopped container during a Linux VM run.

## Open work

Continue container parity with kill and wait. Accurate `wait` needs persisted workload exit status for detached containers, whose launcher currently returns at startup. Detached TTY also needs a console owner. See the [checklist](PLAN.md).
