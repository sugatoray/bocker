# How to keep a service running

Restart a failing container, check its health, and run an init process for signals.

## Restart it when it fails

```bash
bocker run -d --restart on-failure:3 --name worker my-image
```

| Policy | Restarts |
| --- | --- |
| `no` (default) | Never |
| `on-failure[:MAX]` | After a non-zero exit, at most `MAX` times |
| `always` | After any exit |
| `unless-stopped` | The same as `always`, because Bocker has no daemon |

Bocker waits 100 ms before the first restart and doubles the wait after each quick exit, up to one minute. `bocker stop` and `bocker kill` leave the container stopped, and the next `start` resets `RestartCount`.

> [!NOTE]
> The container's monitor restarts it, so policies apply to `run -d`, `start` and `run -it`, but not to foreground runs without a terminal. Nothing restarts containers after the host reboots.

## Check its health

```bash
bocker run -d --health-cmd 'wget -q -O- http://localhost/' --health-interval 10s --health-retries 3 --name web my-image
bocker ps
```

The status starts as `starting`, becomes `healthy` after a check passes, and `unhealthy` after the given number of failures in a row. `bocker ps` shows it, as in `Up 5 minutes (healthy)`, and `bocker inspect web` shows the last five results under `State.Health`. Failures during `--health-start-period` don't count, and a check that runs longer than `--health-timeout` (30 seconds by default) is stopped. The options override the image's `HEALTHCHECK` one at a time, and `--no-healthcheck` turns it off.

## Stop it gently

```bash
bocker create --stop-signal SIGINT --stop-timeout 30 --name app my-image
bocker stop --timeout 5 app
```

The default is `SIGTERM`, then `SIGKILL` after 10 seconds. `-1` waits forever.

## Run an init process

```bash
bocker run --init my-image
```

Use this when the main process doesn't handle signals or doesn't reap its child processes. Bocker mounts its own binary read-only at `/sbin/docker-init` and runs your command under it, with the same exit status. `BOCKER_INIT_BINARY_PATH` names another init.

See also: [`bocker run`](../reference/cli.md#bocker-run) · [`bocker update`](../reference/cli.md#bocker-update) · [Differences from Docker](../concepts/docker-differences.md)
