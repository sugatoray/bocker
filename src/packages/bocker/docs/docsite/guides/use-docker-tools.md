# How to use Docker tools with Bocker

Serve the Docker Engine API from Bocker, so the `docker` CLI, Docker Compose, Testcontainers and CI runners use Bocker's containers.

## Steps

1. Start the service. It serves the Docker Engine API on a Unix socket that only you can open, at `$XDG_RUNTIME_DIR/bocker/docker.sock`:

   ```bash
   bocker system service &
   ```

2. Point Docker at it, with the `bocker` context that the service creates on its default socket:

   ```bash
   docker context use bocker
   ```

   Or for one shell only:

   ```bash
   export DOCKER_HOST=unix://$XDG_RUNTIME_DIR/bocker/docker.sock
   ```

3. Use Docker as usual:

   ```bash
   docker version
   docker run -d --name web alpine sleep 60
   docker ps
   docker rm -f web
   ```

Bocker never switches your Docker context itself, so `docker context use default` takes you back.

## Variations

### Start it on demand with systemd

```bash
bocker system service --install
```

This installs systemd user units: `bocker.socket` on the default socket, and `bocker.service`, which exits after 10 idle minutes. The first `docker` command then starts Bocker by itself. `--uninstall` removes the units. Without systemd, `bocker system service --idle-timeout 10m` exits after ten minutes with no open connection.

### Use another socket

```bash
bocker system service -H unix:///tmp/bocker.sock
```

### On macOS and Windows

The service forwards to the Bocker VM. On macOS, use `docker context use bocker`. On Windows, the service listens on the named pipe `npipe:////./pipe/bocker_engine`:

```powershell
$env:DOCKER_HOST = "npipe:////./pipe/bocker_engine"
```

### Containers that use the Docker socket

A container that mounts `-v /var/run/docker.sock:/var/run/docker.sock`, as Testcontainers and CI runners do, gets Bocker's own Engine API socket.

## What works through it

- `docker version`, `info`, `images`, `ps`, `inspect`, `history`, `network ls`, `volume ls` and `system df`.
- `docker run`, `create`, `start`, `stop`, `restart`, `kill`, `pause`, `rm`, `rename`, `update`, `wait`, `tag`, `rmi`, the prunes, and the `network` and `volume` commands.
- Streams: `docker run` in the foreground, `run -i --rm`, `start -a`, `logs -f`, `exec`, `pull` with progress, `import` and `events`.
- `docker save`, `load`, `login`, `push` and `commit`.
- `docker build`: with BuildKit once `bocker buildkit start` runs it ([Build with BuildKit](build-with-buildkit.md)), or with the classic builder: `DOCKER_BUILDKIT=0 docker build -t NAME .`.
- Docker Compose v2: `up -d`, `ps`, `logs` and `down`.

The service reports API version 1.47, and newer Docker clients adjust to it.

## Troubleshooting

- **`Cannot connect to the Docker daemon`**: the service isn't running, or `DOCKER_HOST` points elsewhere. Check `docker context ls` and that `bocker system service` runs.
- **`docker build` asks for BuildKit**: run `bocker buildkit start`, or build with `DOCKER_BUILDKIT=0`.

See also: [Build with BuildKit](build-with-buildkit.md) · [`bocker system service`](../reference/cli.md#bocker-system-service) · [How Bocker works](../concepts/how-it-works.md)
