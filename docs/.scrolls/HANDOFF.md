# HANDOFF.md — Change of Guard

## Current state

`restart` starts or restarts non-TTY containers in place. It accepts multiple names, a signal, and a timeout. An attached non-TTY container can be stopped and restarted in the background after its previous launch releases the operation lock. TTY containers are detected before shutdown. [Package instructions](../../src/packages/bocker/README.md#work-with-containers)

Local image listing, batch image removal, and local pruning are implemented. Prune protects images referenced by containers.

## Verification

- The new restart regression failed before the command existed. Lifecycle tests now cover created, running, and stopped states, explicit signals, partial batch success, the TTY guard, and handoff from an attached command.
- A disposable Linux VM using the bundled Youki runtime exercised restart in all three states. A writable filesystem marker and detached log history survived restart.
- The prior image-management batch passed an offline npm install and a real stopped-container prune regression in the Linux VM.

## Open work

Continue with log following and wait/exit-status tracking. Detached TTY support is tracked separately. See the [checklist](PLAN.md).
