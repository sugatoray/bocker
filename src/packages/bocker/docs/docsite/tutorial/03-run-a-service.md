# 3. Run a service

Run a web server in the background, reach it through a published port, and look inside it while it runs.

**You'll need:** the previous steps.

## Start it

```bash
bocker run -d --name web -p 8080:80 nginx:alpine
bocker port web
```

```text
web
80/tcp -> 127.0.0.1:8080
```

`bocker port` shows where each published port landed. Without an IP in `-p`, Bocker listens on loopback only. `-p 0.0.0.0:8080:80` listens on every IPv4 interface, and `-p 0:80` picks a free port.

## Run a command in it

```bash
bocker exec web nginx -v
```

```text
nginx version: nginx/1.31.11
```

`exec` runs a command in the running container. `bocker exec -it web sh` opens a shell in it.

## Watch its processes and resources

```bash
bocker top web
bocker stats --no-stream web
```

```text
UID       PID       PPID      C         STIME     TTY       TIME       CMD
30033     18835     18828     0         05:28     ?         00:00:00   nginx: master process nginx -g daemon off;
100100    18851     18835     0         05:28     ?         00:00:00   nginx: worker process
…
CONTAINER ID   NAME   CPU %   MEM USAGE / LIMIT      MEM %   NET I/O   BLOCK I/O     PIDS
54fc875395fd   web    0.00%   17.965MiB / 15.71GiB   0.11%   0B / 0B   0B / 53.2kB   5
```

`top` shows host user and process IDs: the nginx workers run as a container user that maps to one of your subordinate IDs (100100 here). Without `--no-stream`, `stats` keeps updating.

## Follow its logs

```bash
bocker logs --follow web
```

This prints what the container wrote so far and keeps printing until it stops. Press Ctrl+C to stop following; the container keeps running.

## Stop it

```bash
bocker stop web
bocker ps -a
```

```text
web
CONTAINER ID   IMAGE          COMMAND                  CREATED         STATUS                              PORTS     NAMES
54fc875395fd   nginx:alpine   "/docker-entrypoint.…"   2 seconds ago   Exited (0) Less than a second ago             web
```

A stopped container keeps its filesystem. `bocker start web` starts it again, and `bocker rm web` removes it. `bocker rm -f web` removes a running container in one step.

The output on this page was recorded by the [CLI tour](../../cli-tour/README.md) with Bocker 0.36.0.

## Recap

- `run -d --name NAME -p HOST:CONTAINER` runs a named service in the background.
- `port`, `exec`, `top`, `stats` and `logs` look inside it while it runs.
- `stop`, `start` and `rm` manage its life.

Reference: [`bocker run`](../reference/cli.md#bocker-run) · [`bocker exec`](../reference/cli.md#bocker-exec) · Next: [4. Keep data in a volume](04-keep-data-in-a-volume.md) · Previous: [2. Build an image](02-build-an-image.md)
