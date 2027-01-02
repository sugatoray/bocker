# 1. Run a container

Run a command in a container, and see what it leaves behind.

**You'll need:** Bocker [installed](../getting-started/installation.md).

## Run a command

```bash
bocker run --rm alpine:3.22 echo hello
```

```text
Pulled alpine:3.22
hello
```

Bocker didn't have the `alpine:3.22` image, so it pulled it from Docker Hub first (the `Pulled` line goes to standard error). Then it created a container from the image, ran `echo hello` in it, and, because of `--rm`, removed the container when the command ended.

An image name without a registry means Docker Hub: `alpine:3.22`, `docker.io/library/alpine:3.22` and `index.docker.io/alpine:3.22` are the same image. A name without a tag means `:latest`.

## See the image and the containers

```bash
bocker images
bocker ps -a
```

```text
REFERENCE     IMAGE ID
alpine:3.22   sha256:812e99317af7009fea987b5ad913e63f8494c2d6e596b59b6ac8b8f91f7766e8
CONTAINER ID   IMAGE     COMMAND   CREATED   STATUS    PORTS     NAMES
```

The image stays, so the next run starts without a pull. `ps -a` lists running and stopped containers, and the list is empty because `--rm` removed this one.

> [!TIP]
> `bocker images --format table` prints Docker's columns (repository, tag, ID, age and size), and `--format json` one JSON object per image.

## Run it interactively

```bash
bocker run --rm -it alpine:3.22 sh
```

`-i` keeps standard input open and `-t` gives the container a terminal, so you get a shell inside it. Type `exit` to leave. The container is root inside, but that root is your own user on the host: see [Rootless containers](../concepts/rootless-containers.md).

## Keep a container

Without `--rm`, a container stays after it stops, with its changes:

```bash
bocker run --name notes alpine:3.22 sh -c 'echo first > /notes.txt'
bocker start -a notes
bocker cp notes:/notes.txt .
bocker rm notes
```

`start -a` runs the same container again and attaches to its output. `cp` copies a file out of its filesystem, and `rm` removes it.

## Recap

- `bocker run IMAGE COMMAND` pulls a missing image, creates a container and runs the command.
- `--rm` removes the container afterwards; `-it` gives you an interactive terminal.
- Images stay until you remove them with `bocker rmi`.

Reference: [`bocker run`](../reference/cli.md#bocker-run) · Next: [2. Build an image](02-build-an-image.md)
