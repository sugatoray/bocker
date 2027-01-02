# 4. Keep data in a volume

Keep files when a container goes, in a named volume that Bocker manages or in a folder of your own.

**You'll need:** the previous steps.

## Create a volume

```bash
bocker volume create data
bocker volume ls
```

```text
data
DRIVER   VOLUME NAME
local    data
```

A volume is a folder in Bocker's store that outlives the containers that use it.

```bash
bocker volume inspect data
```

```text
[
  {
    "CreatedAt": "2027-01-01T11:12:25.871215416Z",
    "Driver": "local",
    "Labels": {},
    "Mountpoint": "/home/me/.local/share/bocker/volumes/data/_data",
    "Name": "data",
    "Options": {},
    "Scope": "local"
  }
]
```

## Write to it from one container, read from another

```bash
bocker run --rm -v data:/data alpine:3.22 sh -c 'echo saved > /data/note.txt'
bocker run --rm -v data:/data alpine:3.22 cat /data/note.txt
```

The second container prints `saved`: the first one is gone, but the file stayed in the volume. `-v NAME:/PATH` mounts a named volume, and creates it if it doesn't exist.

When a volume is empty, Bocker first copies the image's files at that path into it. Add `:nocopy` (`-v data:/data:nocopy`) to skip that, and `:ro` to mount it read-only.

## Mount a folder of your own

A source that starts with `.` or contains `/` is a folder or file on this computer, not a volume:

```bash
mkdir -p site
echo '<h1>Hello</h1>' > site/index.html
bocker run -d --name page -p 8080:80 -v ./site:/usr/share/nginx/html:ro nginx:alpine
```

`http://localhost:8080` now serves your `index.html`, and edits show at once. `--mount type=bind,src=./site,dst=/usr/share/nginx/html,readonly` does the same. `-v` creates a missing folder on the host, and `--mount` fails instead.

## Remove them

```bash
bocker rm -f page
bocker volume rm data
```

`volume rm` refuses a volume that a container still uses. `bocker volume prune` removes unused anonymous volumes, and `-a` adds unused named ones.

> [!NOTE]
> The `volume` outputs on this page were recorded with Bocker 0.36.0 on Linux, with `/home/me` in place of the real home folder. The `run` commands weren't recorded.

## Recap

- `-v NAME:/PATH` mounts a named volume; `-v ./folder:/PATH` mounts a folder of yours.
- Volumes outlive containers; `bocker rm -v` and `run --rm` remove only anonymous ones.
- `:ro` makes any mount read-only.

Reference: [`bocker volume`](../reference/cli.md#bocker-volume) · Concepts: [Storage](../concepts/storage.md) · Next: [5. Connect containers](05-connect-containers.md) · Previous: [3. Run a service](03-run-a-service.md)
