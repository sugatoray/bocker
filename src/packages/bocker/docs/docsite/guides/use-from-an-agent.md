# How to use Bocker from an AI agent or a script

Run Bocker without a terminal, read its output as JSON, and act on its exit codes.

## Run without prompts or a terminal

- **Don't pass `-t`.** Without a terminal, `run` and `exec` write the workload's standard output and error to yours, unchanged.
- **Skip confirmations** with `-f`: `bocker system prune -f`, `bocker container prune -f`, `bocker image prune -f`, `bocker volume prune -f`, `bocker builder prune -f`.
- **Pass secrets on standard input**: `bocker login --password-stdin`, `bocker registry user add NAME --password-stdin`.
- **Use `bocker workspace --no-tty`** to run a project's tests without a terminal.
- **Use `bocker ui --json`** to start the browser interface and read its address from one line of JSON.

## Read machine-readable output

`--format json` prints one JSON object per line on list commands:

```bash
bocker images --format json
```

```text
{"Containers":"0","Repository":"alpine","Tag":"3.22","Digest":"<none>","ID":"812e99317af7","CreatedAt":"2026-11-05 18:01:05 +0000 UTC","CreatedSince":"8 weeks ago","Size":"8.3MB","SharedSize":"N/A","UniqueSize":"N/A"}
```

A Go template picks fields:

```bash
bocker image inspect --format '{{.Os}}/{{.Architecture}}' alpine:3.22
```

```text
linux/amd64
```

| Command | Machine-readable form |
| --- | --- |
| `ps`, `images`, `volume ls`, `network ls`, `history`, `stats`, `events` | `--format json`, or `--format '{{.Field}}'` |
| `inspect`, `image inspect`, `volume inspect`, `network inspect` | A JSON array, in Docker's layout; `-f`/`--format` takes a template |
| `ps`, `images`, `volume ls`, `network ls` | `-q` prints IDs or names only |
| `run -d`, `create` | The container's name (or ID), on one line |
| `import`, `commit` | The new image ID, on one line |

## Act on exit codes

| Code | Meaning |
| --- | --- |
| `0` | Success |
| `1` | A command that fails with 1 in Docker: `inspect` of a missing object, `ps` errors, a failed Compose dependency, or detaching from `attach` |
| `2` | The command line is wrong: an unknown command or option, or a missing argument |
| `125` | Bocker itself failed: the error is on standard error, after `bocker:` |
| `130` | An attached `compose up` stopped on SIGINT or SIGTERM |
| any other | The workload's own exit status, from `run`, `start -a`, `exec` and `compose run` |

```bash
bocker stop ghost; echo "status $?"
```

```text
bocker: ghost: container ghost does not exist
status 125
```

All of them are in [Errors and exit codes](../reference/errors.md).

## Failure modes to handle

- **No image**: `run` pulls a missing image and prints `Pulled <name>` on standard error first. Use `--pull=never` to fail instead.
- **No network in the container**: the default network has no outbound access. Use `--network host`, or a user-defined network.
- **macOS and Windows**: the first command may take a while, because it starts the VM; "Starting the Bocker VM..." goes to standard error.
- **Running as root** always fails with `run Bocker as a regular, non-root user`.

The outputs on this page were recorded with Bocker 0.36.0 on Linux.

See also: [Errors and exit codes](../reference/errors.md) · [CLI reference](../reference/cli.md) · [Use Docker tools with Bocker](use-docker-tools.md)
