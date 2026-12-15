# Engine API events and saved exec sessions

Status: proposed. Follows slice E4 of [`engine-api.md`](engine-api.md); each part starts with failing tests in `tests/packages/bocker/engine_api.rs`, and finishing it removes its part of the "Engine API streams" row in `meta/DOCKER_DEVIATION.md`.

## Why

`GET /events` compares snapshots of the store every 100 ms (`src/engine_api/events.rs`). That leaves three differences from Docker:

- **No history.** `since` adds nothing; `docker events --since 10m` shows only new events.
- **Missed changes.** A container created and removed within one poll, or a tag added and removed, never appears.
- **Few object types.** Only container and image events; Docker also reports network events (create, connect, disconnect, destroy) and volume events (create, mount, unmount, destroy), plus container `rename`, `update`, `kill`, `stop`, `restart`, `exec_create`, `exec_start` and `exec_die`.

Exec sessions (`src/engine_api/exec.rs`) live in the service's memory, so they are lost when it stops, and containers report `ExecIDs` as null.

Docker's daemon sees every change because every change goes through it. Bocker has no daemon: the CLI, the service, each container's monitor and the network holder all change the store. So the store itself has to record what happens.

## The event log

**File.** `<store>/events.jsonl`, one JSON event per line, in Docker's shape (`Type`, `Action`, `Actor.ID`, `Actor.Attributes`, `scope`, `time`, `timeNano`).

**Writing.** One function, `Store::record_event(kind, action, id, attributes)`, appends a line with `O_APPEND` and one `write` call per line, so concurrent writers from different processes never interleave within a line (lines stay well under `PIPE_BUF`, 4 KiB; longer attribute values are cut). It never fails the operation it records: an error is logged and ignored. Callers:

| Change | Where | Events |
|---|---|---|
| Container created, renamed, updated, removed | `create_record`, `rename_container`, `update`, `remove_container` | `create`, `rename` (with `oldName`), `update`, `destroy` |
| Container started, exited | `launch_execution` and the monitor's exit path in `containers/execution.rs` | `start`, `die` (with `exitCode`) |
| Signals and stops | `kill`, `stop_or_restart` | `kill` (with `signal`), `stop`, `restart` |
| Pause | `set_paused` | `pause`, `unpause` |
| Exec | the service's exec start and exit | `exec_create`, `exec_start`, `exec_die` |
| Images | `install_image` (pull, load, import, build), `tag_image`, image removal | `pull` or `import` or `load` (the caller passes which), `tag`, `untag`, `delete` |
| Networks | `create_network`, `connect_locked`, disconnect, `remove_network_locked` | `create`, `connect`, `disconnect`, `destroy` |
| Volumes | volume creation, `remove_volume_locked`, container start and exit | `create`, `mount`, `unmount`, `destroy` |

**Reading.** The service opens the file, seeks to the first event at or after `since` (a binary search on `timeNano`, since lines are appended in time order per writer and nearly in order overall), replays matching events, then follows the file as `logs -f` follows `output.frames`, until `until` or the client disconnects. Filters stay as they are in `events.rs`, extended to the new types.

**Size.** When the file passes 1 MiB, the writer that notices renames it to `events.1.jsonl` (replacing the previous one) under the store lock, and starts a new file. Readers follow the rename by reopening. Two files keep a few thousand events, like Docker's 1000 in memory, and history survives restarts, which Docker's does not.

**Old stores.** A store without the file starts one on its first change. The snapshot comparison stays as a fallback only for changes made by older Bocker binaries against the same store; it can be removed one release later.

**Cost.** An append per change, a few hundred bytes. No locks beyond the ones callers already hold.

## Saved exec sessions

- `POST /containers/{id}/exec` writes `<bundle>/execs/<id>.json` (the command, user, environment, working directory, terminal and attach flags) instead of keeping it in memory. `GET /exec/{id}/json` reads it; container documents list the files as `ExecIDs`. Removing the container removes them, as Docker does.
- Starting an exec records `running` and the process ID in the file. A detached exec runs under a small `bocker internal-exec` monitor (like `internal-monitor` for containers), which writes the exit code when the command ends, so the result survives a service restart.
- An attached exec still ends if the service stops while a client is connected, as with `dockerd`; the file then records exit code 137 and `Running: false`.
- `exec/{id}/resize` for a saved session needs the terminal: the exec monitor keeps the terminal's master and the service passes sizes through a small control socket in `<bundle>/execs/<id>.sock`.

## Slices

1. **Event log, containers and images.** `record_event` and the container and image callers; the service reads the log with `since` and `until`; rotation. Tests: `--since` replays a stop that happened before the request; a container created and removed at once still shows both events; two processes writing at once give whole lines.
2. **Networks and volumes.** The remaining callers and filter keys (`network`, `volume`). Test: `docker events --filter type=network` sees create, connect, disconnect, destroy.
3. **Saved exec sessions.** Files, `ExecIDs`, the exec monitor. Test: an exec inspected after the service restarts reports its exit code.

## Open questions

- Should the CLI gain `bocker events`, reading the same log? It would be nearly free once the log exists.
- Docker reports `health_status` events; the monitor runs health checks and could record them too.
