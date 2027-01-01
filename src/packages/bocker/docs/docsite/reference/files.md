# Files and folders reference

What Bocker writes where, and the format of the files you can edit; this page covers every file meant for users.

## The data folder

The data folder is `BOCKER_HOME`, or else `$XDG_DATA_HOME/bocker`, or else `~/.local/share/bocker`. On macOS and Windows, the store is inside the Bocker VM, and the client's own files (`terminal.json`) are in `~/.local/share/bocker` on macOS and `%LOCALAPPDATA%\bocker` on Windows.

A new store on Linux holds these entries, as listed after a first pull, a volume and a network:

```text
configs
containers
events.jsonl
images.json
layers
networks
runtime
store.lock
volumes
```

| Entry | Holds |
| --- | --- |
| `images.json`, `configs/`, `layers/` | Images: their tags, configs and layers |
| `containers/` | Containers: their settings and writable root filesystems |
| `volumes/<name>/_data` | Named and anonymous volumes (the `Mountpoint` of `bocker volume inspect`) |
| `networks/` | User-defined networks |
| `events.jsonl` | The event log that `bocker events` and `docker events` read |
| `runtime/` | Runtime state of running containers |
| `store.lock` | The lock that commands take while they change the store |

Other entries appear when a feature is first used:

| Entry | Made by |
| --- | --- |
| `build-cache/` | `RUN --mount=type=cache` in `bocker build` |
| `registry/` | `bocker registry serve`: the registry's images and accounts |
| `registry/https/` | `bocker registry https setup`: the registry's key and certificate, readable only by you |
| `registry-auth.json` | `bocker login`, only when there is no credential store (owner-only, readable text) |
| `buildkit/buildkitd.log` | `bocker buildkit start`: BuildKit's log |
| `terminal.json` | You: the VM shell's terminal settings (below) |

Don't edit the store by hand. Use `bocker` commands, and `bocker system prune` or the other prunes to reclaim space.

## Sockets

| Socket | Served by |
| --- | --- |
| `$XDG_RUNTIME_DIR/bocker/docker.sock` | `bocker system service` (the Docker Engine API) |
| `$XDG_RUNTIME_DIR/bocker/buildkitd.sock` | `bocker buildkit start` |
| `npipe:////./pipe/bocker_engine`, `npipe:////./pipe/bocker_buildkit` | The same, on Windows |

## Files Bocker reads

| File | For |
| --- | --- |
| `/etc/subuid`, `/etc/subgid` | Subordinate ID ranges for container users other than root (or `BOCKER_SUBUID_PATH`, `BOCKER_SUBGID_PATH`) |
| `$DOCKER_CONFIG/config.json`, `~/.docker/config.json` | Docker logins: `credHelpers`, `credsStore`, then `auths` |
| `Dockerfile`, `.dockerignore` | `bocker build` |
| `compose.yaml` and the other Compose names, `.env` | `bocker compose` |

## `terminal.json`

The VM shell of `bocker ui` reads its terminal settings from `terminal.json` in the data folder, or from the file that `BOCKER_UI_TERMINAL_PATH` names. The page reads the file again when you come back to it. If the file has a mistake, the page says where, uses the default look, and doesn't change the file.

```json
{
  "theme": "Night",
  "fontSize": 15,
  "fontFamily": "JetBrains Mono, monospace",
  "cursorStyle": "bar",
  "cursorBlink": false,
  "themes": {
    "Night": {
      "extends": "Nord",
      "background": "#101418",
      "brightBlue": "#7cc7ff"
    }
  }
}
```

Every setting is optional.

| Setting | Type | Values |
| --- | --- | --- |
| `theme` | string | One of your themes, or a built-in one: `Match the app` (the default), `Always dark`, `Bocker`, `Dracula`, `High contrast`, `Light`, `Nord`, `Solarized dark`, `Solarized light` |
| `fontSize` | number | 8 to 40 |
| `fontFamily` | string | Fonts on your computer, in order of preference |
| `cursorStyle` | string | `block`, `bar` or `underline` |
| `cursorBlink` | boolean | `true` or `false` |
| `themes` | object | Your themes, by name |

A theme is an object of colors in the form `#rrggbb`. It can set `background`, `foreground`, `cursor`, `cursorAccent`, `selectionBackground`, `selectionForeground`, and `black`, `red`, `green`, `yellow`, `blue`, `magenta`, `cyan`, `white`, each also with `bright` in front (`brightRed`). `extends` names the built-in theme that the colors you leave out come from; without it, they come from `Bocker`.

See also: [Storage](../concepts/storage.md) · [Environment variables](environment.md) · [Use the browser interface](../guides/use-the-browser-interface.md)
