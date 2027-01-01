# Quickstart

Run a web server in a container, check that it answers, read its logs and remove it: five commands, about five minutes.

**You'll need:** Bocker [installed](installation.md), and network access to Docker Hub. On macOS and Windows, the first command also starts the Bocker VM.

## 1. Pull an image

```bash
bocker pull nginx:alpine
```

```text
Pulled nginx:alpine
```

## 2. Run it in the background

```bash
bocker run -d --name web -p 8080:80 nginx:alpine
```

```text
web
```

`-d` runs the container in the background and prints its name. `-p 8080:80` forwards port 8080 on this computer to port 80 in the container. Bocker listens on loopback (`127.0.0.1`) only, so other computers can't reach it.

## 3. Check that it runs and answers

```bash
bocker ps
curl -sI localhost:8080
```

```text
CONTAINER ID   IMAGE          COMMAND                  CREATED         STATUS         PORTS                    NAMES
54fc875395fd   nginx:alpine   "/docker-entrypoint.…"   2 seconds ago   Up 2 seconds   127.0.0.1:8080->80/tcp   web
HTTP/1.1 200 OK
Server: nginx/1.31.11
…
```

## 4. Read its logs

```bash
bocker logs web
```

```text
/docker-entrypoint.sh: /docker-entrypoint.d/ is not empty, will attempt to perform configuration
…
127.0.0.1 - - [01/Jan/2027:05:28:58 +0000] "HEAD / HTTP/1.1" 200 0 "-" "curl/8.5.0" "-"
```

The last line is the `curl` request from step 3.

## 5. Stop and remove it

```bash
bocker stop web
bocker rm web
```

```text
web
web
```

The image stays, so the next `bocker run` of `nginx:alpine` starts at once. `bocker images` lists it, and `bocker rmi nginx:alpine` removes it.

All output on this page was recorded by the [CLI tour](../../cli-tour/README.md) with Bocker 0.36.0 on Linux.

## Recap

- `bocker pull` gets an image, and `bocker run` pulls it by itself when it's missing.
- `-d` runs in the background, `-p HOST:CONTAINER` publishes a port on loopback.
- `ps`, `logs`, `stop` and `rm` work as in Docker.

Next: [Tutorial](../tutorial/01-run-a-container.md) · See also: [CLI reference](../reference/cli.md#bocker-run) · [Networking](../concepts/networking.md)
