# Engine API events and saved exec sessions

Status: slices 1 and 2 done, with `bocker events` and the `exec_*` events of slice 3; saved exec sessions proposed. Follows slice E4 of [`engine-api.md`](engine-api.md); each part starts with failing tests in `tests/packages/bocker/engine_api.rs`, and finishing it removes its part of the "Engine API streams" row in `meta/DOCKER_DEVIATION.md`.

## Why

Before slice 1, `GET /events` compared snapshots of the store every 100 ms. That left three differences from Docker:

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

## What slice 1 built

- `src/events.rs` holds the log: `Store::record_event`, `append`, rotation, `read` (shared by `GET /events` and the CLI) and Docker's filters. `Store::container_event` adds a container's labels, image and name.
- **Docker's replay rule.** `dockerd` replays its buffer whenever `since` or `until` is given, so `until` alone also replays history. Without either, only new events follow.
- **Reading is a linear scan**, not a binary search: two files of at most about 1 MiB each read in milliseconds. Events are written in nearly but not exactly time order, so the scan also tolerates a few out of order.
- **Image `tag`, `untag` and `delete`** come from comparing the old and new index in `save_index`, so every path that changes tags records them, whatever it is. Docker's order on import is `tag`, then `import`.
- **`stop` just before `die`.** Docker 29.10.2 writes `kill`, `disconnect`, `unmount`, `stop`, `die`, and then `destroy`, or `start` and `restart`, in every run measured. An earlier version of this page had `stop` last. In Bocker, whatever records the end writes `stop` too. A stop holds `stop.lock` in the execution while it waits, so a stop that was interrupted leaves no event. A signal holds `signal.lock` until its `kill` event is written, and the end waits for that, up to 2 s. Cleanup after a failed start writes no `stop`.
- **No snapshot fallback.** No Bocker release has shipped, so no older binary writes to a store without logging; the snapshot comparison was removed rather than kept for a release.
- **`bocker events`** (and `bocker system events`) reads the same log: `--since`/`--until` take a Unix timestamp, an RFC 3339 time, a date, or a duration before now; `--filter key=value`; `--format json` or a Go template with Docker's field names (`.Type`, `.Action`, `.Actor.ID`, `.Actor.Attributes`, `.TimeNano` …). Times print in UTC; Docker prints local time.
- Tests: `events_keep_a_history`, `events_record_container_controls` and `bocker_events_reads_the_same_history` in `engine_api.rs` (all failed first), and unit tests for concurrent writers, rotation, windows and following.

## What slice 2 built, with the exec events

Checked against the source of moby 28.5.2.

- **Networks.** `create`, `destroy` and `prune` come from the store functions in `networks.rs`. A start records `connect` for each network, the predefined ones too, and the end of the run records `disconnect`. `network connect` and `disconnect` record events only when they change a running container, as in Docker.
- **Volumes.** `create` (only for a new volume), `destroy` and `prune` come from `volumes.rs`. Each run records `mount` and `unmount` for each volume.
- **Order.** `connect`, `mount`, `start`, then `disconnect`, `unmount`, `stop` after a stop, `die`. Docker cleans up before it logs `die`.
- **`attached.json`.** Each execution lists what it connected and mounted (`containers/attached.rs`). Whoever sees the end first (the monitor, an attached start or a failed launch) reads and removes the file, so each `connect` and `mount` gets one counterpart. A monitor that is killed records none.
- **Exec.** `bocker exec` and the Engine API record `exec_create: COMMAND`, `exec_start: COMMAND` and `exec_die`, with `execID`. The command is cut at 512 bytes with the rest of the action.
- **No events for health checks.** Docker records `exec_*` events for each check. A check every 5 seconds would fill both log files in a few hours and push out the history, so Bocker leaves them out.
- **Filters.** `container`, `network` and `volume` match the start of the ID or name of any object, whatever its type: this is what Docker does. `event=exec_create` matches the action without its command.

## Saved exec sessions

- `POST /containers/{id}/exec` writes `<bundle>/execs/<id>.json` (the command, user, environment, working directory, terminal and attach flags) instead of keeping it in memory. `GET /exec/{id}/json` reads it; container documents list the files as `ExecIDs`. Removing the container removes them, as Docker does.
- Starting an exec records `running` and the process ID in the file. A detached exec runs under a small `bocker internal-exec` monitor (like `internal-monitor` for containers), which writes the exit code when the command ends, so the result survives a service restart.
- An attached exec still ends if the service stops while a client is connected, as with `dockerd`; the file then records exit code 137 and `Running: false`.
- `exec/{id}/resize` for a saved session needs the terminal: the exec monitor keeps the terminal's master and the service passes sizes through a small control socket in `<bundle>/execs/<id>.sock`.

## Slices

1. **Event log, containers and images.** `record_event` and the container and image callers; the service reads the log with `since` and `until`; rotation. Tests: `--since` replays a stop that happened before the request; a container created and removed at once still shows both events; two processes writing at once give whole lines.
2. **Networks and volumes** (done). The remaining callers and filter keys (`network`, `volume`). Test: `docker events --filter type=network` sees create, connect, disconnect, destroy.
3. **Saved exec sessions** (the `exec_*` events are done). Files, `ExecIDs`, the exec monitor. Test: an exec inspected after the service restarts reports its exit code.

## Open questions

- ~~Should the CLI gain `bocker events`?~~ Yes; built with slice 1.
- Docker reports `health_status` events; the monitor runs health checks and could record them too.
