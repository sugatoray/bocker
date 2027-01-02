# 7. Clean up

See what uses disk space, and remove what you don't need.

**You'll need:** the previous steps.

## See what uses space

```bash
bocker system df
```

```text
TYPE            TOTAL     ACTIVE    SIZE      RECLAIMABLE
Images          4         0         220.4MB   220.4MB (100%)
Containers      0         0         0B        0B
Local Volumes   0         0         0B        0B
Build Cache     1         0         2.048kB   2.048kB
```

`-v` lists each image, container, volume and cache entry.

## Remove one kind at a time

| To remove | Run |
| --- | --- |
| Stopped containers | `bocker container prune` |
| Images that no container uses and no tag names | `bocker image prune` (`-a` for all unused images) |
| Unused anonymous volumes | `bocker volume prune` (`-a` for named ones too) |
| Networks with no members | `bocker network prune` |
| The build cache | `bocker builder prune` |

Each asks before it removes anything; `-f` skips the question. `--filter until=24h` and `--filter label=stage=test` narrow what goes.

## Remove it all at once

```bash
bocker system prune
```

This removes stopped containers, unused networks, dangling images and unused build cache, after it asks. `-a` also removes every image that no container uses, and `--volumes` unused anonymous volumes. Named volumes always stay.

The `system df` output was recorded by the [CLI tour](../../cli-tour/README.md) with Bocker 0.36.0.

## Recap

- `bocker system df` shows where the space goes.
- Each `prune` removes one kind, `system prune` several, and all of them ask first.

You've finished the tutorial. The [how-to guides](../guides/use-docker-tools.md) cover tasks one at a time, and [Concepts](../concepts/how-it-works.md) explains how Bocker works.

Reference: [`bocker system prune`](../reference/cli.md#bocker-system-prune) · Previous: [6. Run a Compose project](06-run-a-compose-project.md)
