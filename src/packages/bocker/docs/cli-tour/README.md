# Bocker CLI tour

[`cli-tour.html`](cli-tour.html) shows what the Bocker command line prints: recorded terminal sessions, and the help of every command with a search box. It is one file, so download it and open it in a browser. Offline, it uses your system's fonts. Nothing here ships in the npm packages.

| File | What it is |
| --- | --- |
| [`sessions.yaml`](sessions.yaml) | The commands to record, in tabs. |
| [`template.html`](template.html) | The layout, styles and script of the page. |
| [`recording.json`](recording.json) | What the commands printed. Generated. |
| [`cli-tour.html`](cli-tour.html) | The page. Generated, so don't edit it by hand. |

## Rebuild it

Run these at the repository root, after `npm ci`. `BOCKER` is the program to record, such as `src/packages/bocker/target/release/bocker`. Without it, the `bocker` on your `PATH` is recorded.

| Command | What it does |
| --- | --- |
| `npm run tour` | Rebuild the page from the recording. Needs no Bocker. |
| `npm run tour:help -- BOCKER` | Record the help of every command, then rebuild the page. |
| `npm run tour:record -- BOCKER` | Record the help and the sessions, then rebuild the page. |
| `npm run tour:check` | Report an out-of-date page, or a command or option that the help lacks, without writing files. |

`tour:record` needs a Linux host that can run Bocker containers, network access, and free ports 8080 and 8081. It works in a temporary store and removes it afterwards, so it never touches your containers. If a command ends with another status than `sessions.yaml` expects, it stops and writes nothing.

The recording replaces your computer's name and the store's path. Check `recording.json` for anything else you don't want to share before you commit it: `bocker info` also shows the system, CPU count and memory.
