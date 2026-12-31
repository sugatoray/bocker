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
| Containers | List, filter, run (with chosen folders), start, stop, delete, live logs, details | CPU and memory, terminal, browsing files |
| Images | List, pull with progress, run, delete | Build from a folder |
| Volumes and networks | List, delete | Create |
| Engine | VM state, start, stop, resources, forwarded ports | Change resources |

The split follows what Bocker already has:

- The Engine API lists and changes all of these. It streams logs and pull progress, and it reports events, so the page can update itself.
- It has no route for CPU and memory, although `bocker stats` measures them. It has none for copying files.
- It can run a terminal, but a browser needs a WebSocket bridge to reach it.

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

### What this cannot stop

A harmful program or browser extension that runs under your own account can get past these protections. Such a program can already read your files and run `bocker` without the app.

## Order of work

1. The `bocker ui` command, the server and its protections, each with a test that tries the attack.
2. The read-only screens, live updates and logs.
3. Actions: run (with the folder rule), start, stop, delete, pull, and VM start and stop.
4. Explore and My registry, which can be built alongside steps 2 and 3.
5. A test on a Mac before release.
6. CPU and memory, then the terminal. The terminal comes last because it needs more security work.
