# How to develop in a workspace

Run a shell, a build or your tests in a container, with your project folder mounted.

## Steps

From your project folder:

```bash
bocker workspace -- node:22 sh
bocker workspace -- node:22 npm test
```

The current folder is mounted at `/workspace`, which is also the working directory, and edits persist on the host. A terminal is allocated when standard input and output are terminals. The container is removed when the command ends.

## Variations

### Read-only

```bash
bocker workspace --read-only -- node:22 ls
```

### Another mount point, or keep the container

- `--workdir /app` mounts the folder at `/app` instead.
- `--keep` keeps the container after it exits.
- `--no-tty` never allocates a terminal, for scripts.

### The same with `run`

```bash
bocker run --rm -it -v "$PWD":/workspace -w /workspace node:22 sh
```

> [!WARNING]
> The image can read and change everything in the folder. Use images you trust.

See also: [`bocker workspace`](../reference/cli.md#bocker-workspace) · [Rootless containers](../concepts/rootless-containers.md)
