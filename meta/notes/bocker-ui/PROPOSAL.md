# Bocker browser interface: proposal

One browser app, opened with a new command, `bocker ui`, at an address such as `http://127.0.0.1:7070`. It has a section for this computer (containers, images, volumes, networks and the VM) and a section for registries. Bocker's existing Docker Engine API does most of the work.

**Decision, 31 December 2026:** the maintainer approved this proposal with the core first. The column "First version" below is that core. The app is for a release after 0.34.0. The core is built: [MAINTAINERS.md](../../MAINTAINERS.md#browser-interface) describes the code.

## Mockups

Open the HTML files in a browser. They work without a server, and all their data is sample data.

| Mockup | Shows |
| --- | --- |
| [`desktop-mockup.html`](desktop-mockup.html) | Containers, images, volumes, networks and the VM. Add `?start=logs` or `?start=stopped` to the address to open the log view or a stopped VM. |
| [`hub-mockup.html`](hub-mockup.html) | Explore (Docker Hub) and My registry |

![Containers in the desktop mockup](desktop-mockup.png)

![Explore in the Docker Hub mockup](hub-mockup.png)

`mockup.js` draws both pages. The real interface does not use it.

## One app, not two

The two sections meet often: you find an image in Explore, pull it, and run it from Images. One app has one address, one command, one access check and one look. The accounts of the local registry stay as they are, so My registry still asks for its own sign-in.

## First version and later

| Screen | First version | Later |
| --- | --- | --- |
| Dashboard | Added after the core: the opening view, with the VM's state and a button to start or stop it | |
| Containers | List, filter, run (with chosen folders), start, stop, delete, live logs, details | CPU and memory, terminal, browsing files |
| Images | List, pull with progress, run, delete | Build from a folder |
| Volumes and networks | List, delete | Create |
| Engine | VM state, start, stop, resources, forwarded ports | Change resources |
| VM shell (macOS and Windows) | Added after the core: commands inside the VM itself | |

The split follows what Bocker already has:

- The Engine API lists and changes all of these. It streams logs and pull progress, and it reports events, so the page can update itself.
- It has no route for CPU and memory, although `bocker stats` measures them. It has none for copying files.
- It can run a terminal in a container, but the browser interface has no way to it yet. The shell in the VM shows one way.

## Closing the app

**Decision, 31 December 2026:** closing the page or ending `bocker ui` leaves the VM and its containers running. Only the button on the dashboard, the one in Engine, or `bocker machine stop` stops the VM. The dashboard says so. A later desktop app follows the same rule.

## How the page reaches the VM on a Mac

The `bocker` command on the Mac serves the page. It passes requests to the Engine API in the VM over the connection that `bocker system service` uses.

The alternative is to serve the page in the VM and let the port forwarder bring it to the Mac, as `bocker registry serve` does. That is less code, but the page would disappear when the VM stops, so it could never offer to start it.

The registry dashboard supplies the look and the way its page is packed into the program. Its web server cannot be reused, because the Mac build leaves it out. A small server on the Mac side is the main new part. Windows has a matching route into WSL2, which needs its own test.

## Security

Anyone who can control Bocker can start a container that reads and changes your home folder, because the VM shares it. A localhost address alone does not protect against that. Other websites in your browser, other users of the computer and pages from your own containers can all try to call it.

| Threat | Protection |
| --- | --- |
| Another computer connects | Listen on `127.0.0.1` only, with no option to change it in the first version |
| Another user of the computer opens the address | Every request needs a random key, made new each time `bocker ui` starts |
| Another website sends requests | Refuse requests whose origin is not the app itself |
| A website points its own name at your computer | Refuse any host name other than the app's own address |
| A page from one of your containers steals the key | Keep the key in the app's own tab and send it in a header, never in a cookie, because browsers share cookies between ports |
| A container name or log line contains code | Show it as text only, and allow scripts only from the app |
| A container started from the page reads your files | Share no folder unless you pick one, and ask before sharing your whole home folder |

`bocker ui` opens the browser already signed in. It passes a one-time code through a private file that only you can read, so the key never appears in the address bar or the process list. The server offers the page a fixed list of actions, not the whole Engine API.

### Folders

**Decision, 31 December 2026:** the maintainer added this rule to the first version.

- A container that you run from the page gets none of your folders, unless you pick them in the Run dialog.
- To share your whole home folder, or a folder that contains it, you must confirm it first.
- The server applies both rules too, so a request that skips the dialog gets the same answer.

### Shell inside the VM

**Decision, 31 December 2026:** the maintainer asked for a shell that runs commands inside the VM. It is separate from a terminal in a container, which still comes later.

**It gets around the folder rule.** The VM shares your whole home folder (on Windows, your drives), and the shell sees all of it. The fixed list of actions doesn't limit it either. So the shell asks you first, as Run does before it shares the whole home folder. The server refuses a shell without that yes. The page asks once, until you reload it.

A container that you run from the page still gets only the folders that you pick. A container that you start with a command in the shell can get any folder.

| Question | Answer |
| --- | --- |
| Who can open it? | Only the opened page. The shell uses ordinary requests, so each key press passes the checks for the key, the address and the origin. |
| Why no WebSocket? | A browser can't send the key in a header with one, so it would need a second access check. |
| Which user is it? | `bocker`, the VM's user that runs your containers. It isn't root. |
| What if the tab closes, or `bocker ui` ends? | The shell gets the signal that a closed terminal sends, and ends with the command that it runs. A command that you put in the background can go on until the VM stops. |
| Does it start the VM? | No. It says that the VM is stopped. |
| How many? | Three at once, because a browser opens only six connections to one address. |
| What about Linux? | There is no VM, so there is no VM shell. |

The guest's agent starts the shell, as it starts each `bocker` command. The VM image needs the same Bocker version, and each release already has its own image.

The terminal on the page is [xterm.js](https://xtermjs.org), packed into the program. It loads nothing from the internet, and the page's rule against scripts and styles from elsewhere stays as it is.

**Its colors** come from a built-in theme or from the user's own. The page keeps the choice in `terminal.json` in Bocker's data folder, so it lasts after the browser closes, and you can edit or share the file. The server checks each value. It never writes over a file that has a mistake.

### What this cannot stop

A harmful program or browser extension that runs under your own account can get past these protections. Such a program can already read your files and run `bocker` without the app.

## Order of work

1. The `bocker ui` command, the server and its protections, each with a test that tries the attack.
2. The read-only screens, live updates and logs.
3. Actions: run (with the folder rule), start, stop, delete, pull, and VM start and stop.
4. Explore and My registry, which can be built alongside steps 2 and 3.
5. A test on a Mac before release.
6. The shell inside the VM.
7. The dashboard, and the preparations for a desktop app.
8. CPU and memory, then a terminal in a container.

## Future Plan - Deferred

A desktop app made with [Tauri](https://tauri.app) can show the same interface in a window of its own, with an icon in the menu bar. It is not planned for a release yet.

**How it would work:** the app starts `bocker ui` in the background and shows its page. There is no second version of the interface, and the app runs the `bocker` command instead of a Bocker library.

### Prepared now

| Preparation | Why |
| --- | --- |
| `bocker ui --json` prints the address as one line of JSON | The app reads it without parsing a sentence. The address has a one-time code, so the app must not log it. |
| `bocker ui --exit-with-stdin` stops when its standard input closes | The server ends with the app, also when the app crashes. The VM goes on. |
| `desktop/ui/platform.js` holds the steps that a browser does in its own way: opening links and choosing folders | The app replaces one file to use the computer's own folder dialog. |
| `make test-ui-webkit` checks the page in WebKit | On a Mac, Tauri uses WebKit, the engine of Safari. |

### Deferred

- **The Tauri app itself,** with its menu bar icon, notifications and automatic updates.
- **Apple signing.** It needs a paid Apple Developer account, which costs about 100 US dollars a year. Without it, macOS warns people who download the app. An app that you build on your own Mac runs without it.

### Rules for the app

- The key and all checks of the server stay on, because other programs and websites can still reach its port.
- The page gets only the few native features that it needs, such as the folder dialog. Otherwise a flaw in the page could reach much more of the computer.
- Closing the app leaves the VM running. If the app starts the VM, the VM must not be the app's child process.
