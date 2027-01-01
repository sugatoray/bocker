# How to use the browser interface

Open `bocker ui` to manage containers, images, your local registry and the Bocker VM from a web page.

## Steps

1. Start it:

   ```bash
   bocker ui
   ```

   Your browser opens `http://127.0.0.1:7070`, reachable from this computer only.

2. From the page you can:
   - run, start, stop and delete containers, and follow their logs;
   - pull and delete images, and search Docker Hub;
   - see the images in your [local registry](run-a-local-registry.md), and delete tags;
   - on macOS and Windows, start and stop the Bocker VM, and open a shell inside it.

3. Press Ctrl+C in the terminal to stop the interface. The VM and your containers keep running.

Each page gets a key of its own, so other websites, other users of the computer and pages from your containers can't use the interface. A harmful program that runs as you can still do what you can do.

## Variations

### Another port

```bash
bocker ui --port 7171
```

Or set `BOCKER_UI_PORT`.

### No browser on this machine

`--no-open` prints the address instead. It works once, within five minutes.

### From another program

```bash
bocker ui --json
```

This prints one line, such as `{"reused":false,"url":"http://127.0.0.1:7070/#…"}`, and doesn't open a browser. `reused` says that a running `bocker ui` already serves the page. With `--exit-with-stdin`, the interface ends when its standard input closes.

### Themes

The gear has **Lights Out** (the default), **Lights Out Green**, **Lights Out Mint**, **Evergreen** and **Panes**, each in light and dark. It also has high contrast, a contrast slider and a brightness slider for the light page. The Panes theme has keyboard shortcuts: press `?` for the list.

### Terminal colors of the VM shell

Write your settings in `terminal.json` in Bocker's data folder, or in the file that `BOCKER_UI_TERMINAL_PATH` names:

```json
{
  "theme": "Night",
  "fontSize": 15,
  "cursorStyle": "bar",
  "themes": {
    "Night": { "extends": "Nord", "background": "#101418", "brightBlue": "#7cc7ff" }
  }
}
```

Every setting is in [Files and folders](../reference/files.md#terminaljson).

## Troubleshooting

- **`bocker ui` stops with an error about `BOCKER_HOST`**: it shows this computer's VM only. Run `unset BOCKER_HOST`, or remove it from your shell's startup file.
- **My registry doesn't show**: the page looks on port 5000. Set the same `BOCKER_REGISTRY_PORT` for `bocker ui` and `bocker registry serve`. A registry with a certificate of your own doesn't show.
- **The VM shell is missing** after an update: a VM from before 0.35.0 needs updating too; the page says how.

See also: [`bocker ui`](../reference/cli.md#bocker-ui) · [The Bocker VM](../concepts/the-bocker-vm.md)
