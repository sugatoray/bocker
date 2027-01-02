# 6. Run a Compose project

Start a web server and a cache from one `compose.yaml`, check them, and take them down.

**You'll need:** the previous steps.

## Write the project

Make a folder named `app`, and save this in it as `compose.yaml`:

```yaml
services:
  web:
    image: nginx:alpine
    ports: ["8081:80"]
  cache:
    image: redis:alpine
```

## Start it

From the `app` folder:

```bash
bocker compose up -d
bocker compose ps
```

```text
Network app_default Created
app-cache-1
app-web-1
NAME          IMAGE          STATUS
app-cache-1   redis:alpine   running
app-web-1     nginx:alpine   running
```

The project is named after its folder (`app`). Compose made the network `app_default`, put both services on it, and named each container `<project>-<service>-1`. `-p NAME` picks another project name.

## Use the services

```bash
curl -sI localhost:8081
bocker compose exec cache redis-cli ping
bocker compose logs web
```

```text
HTTP/1.1 200 OK
Server: nginx/1.31.11
…
PONG
==> web <==
/docker-entrypoint.sh: /docker-entrypoint.d/ is not empty, will attempt to perform configuration
…
```

Without `-d`, `compose up` stays attached and shows each service's output with its name in front. Ctrl+C stops the services.

## Take it down

```bash
bocker compose down
```

```text
Network app_default Removed
```

`down` removes the containers and the project's networks. Named volumes stay unless you add `--volumes`.

The output on this page was recorded by the [CLI tour](../../cli-tour/README.md) with Bocker 0.36.0.

## Recap

- `compose up -d` creates and starts every service on a project network.
- `compose ps`, `exec` and `logs` work per service.
- `compose down` removes containers and networks, and keeps named volumes.

Reference: [Compose](../reference/compose.md) · [`bocker compose`](../reference/cli.md#bocker-compose) · Next: [7. Clean up](07-clean-up.md) · Previous: [5. Connect containers](05-connect-containers.md)
