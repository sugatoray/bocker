# Example Dockerfiles

Small Dockerfiles that build and run with Bocker. Copy one into your project and change it. They also build with Docker.

| File | What it shows | Sample app |
| --- | --- | --- |
| [`Dockerfile.workspace`](Dockerfile.workspace) | A shell with a copy of your folder, as the user `workspace` | None: it takes any folder |
| [`Dockerfile.python`](Dockerfile.python) | A Python web app, with its packages installed by `uv` | [`python/`](python/) |
| [`Dockerfile.node`](Dockerfile.node) | A Node.js web app, with its packages installed by `npm ci` | [`node/`](node/) |
| [`Dockerfile.rust`](Dockerfile.rust) | A build in two stages. The final image holds only the program. | [`rust/`](rust/) |
| [`Dockerfile.web`](Dockerfile.web) | A static website on nginx, with a health check | [`web/`](web/) |

Run these commands from the top folder of the repository.

## Workspace

```sh
bocker build -f dockerfiles/Dockerfile.workspace -t workspace-example PATH/TO/FOLDER
bocker run -it --rm workspace-example
```

- Changes in the container don't reach your folder, and `--rm` deletes them when you exit.
- The build copies everything in the folder. List secrets and large folders, such as `.env`, `.git` and `node_modules`, in a `.dockerignore` file in that folder.
- A command of your own, such as `bocker run --rm workspace-example ls`, runs as `root`.

## Python

This example needs Bocker 0.34.0 or later.

```sh
bocker build -f dockerfiles/Dockerfile.python --network host -t python-example dockerfiles/python
bocker run -it --rm -p 8000:8000 python-example
```

Open <http://localhost:8000>. Press Ctrl+C to stop.

## Node.js

This example needs Bocker 0.34.0 or later.

```sh
bocker build -f dockerfiles/Dockerfile.node --network host -t node-example dockerfiles/node
bocker run -it --rm -p 3000:3000 node-example
```

Open <http://localhost:3000>. Press Ctrl+C to stop.

## Rust

```sh
bocker build -f dockerfiles/Dockerfile.rust -t rust-example dockerfiles/rust
bocker run --rm rust-example Ferris
```

It prints `Hello, Ferris, from Rust in Bocker!`.

## Website

```sh
bocker build -f dockerfiles/Dockerfile.web -t web-example dockerfiles/web
bocker run -d --name web -p 8080:80 web-example
bocker ps
```

Open <http://localhost:8080>. After a few seconds, `bocker ps` shows `(healthy)`. To stop and remove the container, run `bocker rm -f web`.

## Where Bocker differs from Docker

- **Network in builds:** `RUN` steps have no network unless you build with `--network host`. The Python and Node.js examples need it to download packages.
- **File owners:** a container sees the files of its image as owned by `root`. An app that only reads its files can still run as another user, with `USER` near the end. An app that writes to them needs a `chown` when it starts, as in `Dockerfile.workspace`.
- **Users in builds:** `RUN` steps can't change file owners or switch users, so put `USER` after the last `RUN`.
- **Files from another image:** `COPY --from` takes only the name of a stage. For an image, add a stage such as `FROM ghcr.io/astral-sh/uv:0.14 AS uv` first.
