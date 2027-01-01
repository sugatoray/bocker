# Storage

Everything Bocker keeps is in one folder of yours, the store: images, containers, volumes, networks, the build cache and the event log.

## Where the store is

| Setting | Store |
| --- | --- |
| `BOCKER_HOME` is set | That folder |
| `XDG_DATA_HOME` is set | `$XDG_DATA_HOME/bocker` |
| Otherwise | `~/.local/share/bocker` |

`bocker info` shows it as `Docker Root Dir`. On macOS and Windows the store is inside the Bocker VM, and the VM's data disk holds it. If you used Crateport, Bocker uses its data in place: it reads `CRATEPORT_HOME` when `BOCKER_HOME` is unset, or the old default folder if the new one doesn't exist.

[Files and folders](../reference/files.md) lists what is inside.

## What outlives what

| Object | Lives until | Notes |
| --- | --- | --- |
| Image | `bocker rmi`, or a prune | Kept while any container uses it, unless you pass `--force` |
| Container | `bocker rm`, or `--rm` when it exits | Each has its own writable root filesystem, kept while it's stopped |
| Named volume | `bocker volume rm`, or `volume prune -a` | Outlives every container; `compose down` keeps it unless `--volumes` |
| Anonymous volume | Its container's `rm -v`, `run --rm`, or `volume prune` | Made by `-v /path` and by an image's `VOLUME` |
| Host-folder volume | The folder is yours: `volume rm` leaves it alone | `--opt type=none --opt o=bind --opt device=/path` |
| Build cache | `bocker builder prune`, or the 10 GB limit | Least recently used steps go first |

## Volumes and copy-up

When a container mounts an empty volume, Bocker first copies the image's files at that path into it, as Docker does. `:nocopy` skips that. Binds never copy: the host folder is mounted as it is.

## The build cache

`bocker build` keeps the changes that each `RUN`, `COPY`, `ADD` and `WORKDIR` step made, and reuses them while the step and everything before it stay the same. It compares file contents and permissions, not times. `RUN --mount=type=cache` keeps its caches under `BOCKER_HOME/build-cache`, next to the cached steps. Past 10 GB, the changes used least recently go first.

## Why it works this way

A single folder that belongs to you needs no root, is easy to back up or move, and lets `BOCKER_HOME` give each project or test run a store of its own. Keeping Docker's lifetimes for images, containers and volumes means Docker habits carry over.

## Trade-offs and limits

- **Flat images.** The builder stores one flattened layer per image, and `commit` adds one layer.
- **Only the `local` volume driver**, with host-folder options only.
- **Sizes leave out files closed to you**, such as folders a container made readable only to another user.

See also: [4. Keep data in a volume](../tutorial/04-keep-data-in-a-volume.md) · [7. Clean up](../tutorial/07-clean-up.md) · [Files and folders](../reference/files.md)
