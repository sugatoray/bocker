# Bocker

Bocker runs Linux containers without Docker or Podman: one rootless command, installed with npm, on Linux, macOS and Windows.

It takes the Docker commands you know (`run`, `build`, `ps`, `compose`, `push`) and runs them without a daemon or root. On Linux it runs containers directly as your own user. On macOS and Windows it starts a small Linux VM for you and sends each command there.

```bash
npm install --global @sugatoray-ai/bocker
bocker run -d --name web -p 8080:80 nginx:alpine
bocker ps
```

```text
Pulled nginx:alpine
web
CONTAINER ID   IMAGE          COMMAND                  CREATED         STATUS         PORTS                    NAMES
54fc875395fd   nginx:alpine   "/docker-entrypoint.…"   2 seconds ago   Up 2 seconds   127.0.0.1:8080->80/tcp   web
```

`http://localhost:8080` now answers from nginx. The output above was recorded by the [CLI tour](../cli-tour/README.md) with Bocker 0.36.0 on Linux, where the pull was a command of its own.

## Features

- **Docker's commands and options**: containers, images, builds, volumes, networks and Compose, with Docker's output formats, `--filter` and `--format` templates.
- **Rootless by design**: Bocker refuses to run as root, and a container never gets more access than the user who started it.
- **One install everywhere**: `npm install --global @sugatoray-ai/bocker` picks the native binary for Linux x64 or ARM64, macOS or Windows.
- **A managed VM on macOS and Windows**: the first container command starts it, with your home folder (macOS) or drives (Windows) shared at the same paths.
- **Builds from a Dockerfile**: multi-stage builds, `RUN --mount` caches and secrets, and a step cache. Optional rootless BuildKit serves `docker build`.
- **Works with Docker tools**: `bocker system service` serves the Docker Engine API, so the `docker` CLI, Docker Compose and Testcontainers can use Bocker.
- **A registry of your own**: `bocker registry serve` runs an OCI registry with accounts, grants, HTTPS and a dashboard.
- **A browser interface**: `bocker ui` shows your containers, images, registry and VM.
- **Safer defaults than Docker**: seven capabilities, no-new-privileges, a seccomp filter, no outbound network unless you ask for it, and published ports on loopback.

## Documentation

### Getting started

- [Why Bocker](getting-started/why-bocker.md): what Bocker is for, how it compares with Docker and Podman, and when it isn't the right tool.
- [Installation](getting-started/installation.md): install with npm on Linux, macOS or Windows, and check that it works.
- [Quickstart](getting-started/quickstart.md): pull an image, run a web server, read its logs and clean up, in five minutes.

### Tutorial

- [1. Run a container](tutorial/01-run-a-container.md): run a command in a container, and see the image and containers it leaves.
- [2. Build an image](tutorial/02-build-an-image.md): write a Dockerfile, build it, and see the step cache at work.
- [3. Run a service](tutorial/03-run-a-service.md): run a web server in the background, publish its port, and look inside it.
- [4. Keep data in a volume](tutorial/04-keep-data-in-a-volume.md): keep files when a container goes, with a named volume or a folder of your own.
- [5. Connect containers](tutorial/05-connect-containers.md): put two containers on one network so they reach each other by name.
- [6. Run a Compose project](tutorial/06-run-a-compose-project.md): start several services from one `compose.yaml`.
- [7. Clean up](tutorial/07-clean-up.md): see what uses disk space, and remove what you don't need.

### How-to guides

- [Use Docker tools with Bocker](guides/use-docker-tools.md): point the `docker` CLI, Docker Compose and Testcontainers at Bocker.
- [Build with BuildKit](guides/build-with-buildkit.md): install rootless BuildKit and use it for `docker build`.
- [Push images to a registry](guides/push-to-a-registry.md): log in, push, and publish a multi-platform image.
- [Run a local registry](guides/run-a-local-registry.md): serve a registry with accounts, HTTPS and a dashboard.
- [Use the browser interface](guides/use-the-browser-interface.md): open `bocker ui`, and choose its port, theme and terminal colors.
- [Develop in a workspace](guides/develop-in-a-workspace.md): run a shell or tests with your project folder mounted.
- [Move images as files](guides/move-images-as-files.md): save, load, import and export Docker and OCI archives.
- [Limit and secure a container](guides/limit-and-secure-a-container.md): set memory, CPU and process limits, users, and capabilities.
- [Keep a service running](guides/keep-a-service-running.md): restart policies, health checks and an init process.
- [Install behind a firewall](guides/install-behind-a-firewall.md): get the VM image through npm or a mirror instead of GitHub.
- [Use Bocker from an AI agent or a script](guides/use-from-an-agent.md): run it without a terminal, read JSON output, and handle exit codes.

### Concepts

- [How Bocker works](concepts/how-it-works.md): the npm launcher, the native binary, the store, and the runtime, with no daemon.
- [Rootless containers](concepts/rootless-containers.md): how your user becomes root in a container, and what that means for files and users.
- [The Bocker VM](concepts/the-bocker-vm.md): how macOS and Windows run Linux containers, and how paths and ports cross over.
- [Networking](concepts/networking.md): the isolated default, published ports, and user-defined networks.
- [Storage](concepts/storage.md): where images, containers, volumes and caches live, and what outlives what.
- [Differences from Docker](concepts/docker-differences.md): the behavior that differs from Docker on purpose, and what Bocker adds.

### Reference

- [CLI](reference/cli.md): every command and option, with the help that `bocker` prints (generated).
- [Dockerfile](reference/dockerfile.md): the instructions, options and variable forms that `bocker build` supports.
- [Compose](reference/compose.md): the Compose file keys, variables and commands that `bocker compose` supports.
- [Environment variables](reference/environment.md): every variable that `bocker` reads.
- [Files and folders](reference/files.md): what Bocker writes where, and the format of `terminal.json`.
- [Errors and exit codes](reference/errors.md): what each exit code means, and common errors with their cause and fix.

### Help

- [FAQ and troubleshooting](faq.md): answers to common questions and fixes for common problems.

### License

- [License](license.md): Bocker's license, and the licenses of the programs its packages bundle.

## Ways to read these docs

- **These Markdown pages**, on GitHub or in your editor.
- **One web page** with tabs, search and themes: run `npm run docs:html` at the repository root, then open `docs/docsite/index.html` (next to this page) in a browser. The gear at its top right picks a theme, and the moon/sun button switches light and dark. The `Bocker docs` workflow builds the same page for GitHub Pages.
- **For AI agents:** [`llms.txt`](llms.txt) (an index of every page) or [`llms-full.txt`](llms-full.txt) (every page in one file).

Also see the [package README](../../README.md), the [changelog](../../CHANGELOG.md), the [Docker CLI parity table](../../../../../docs/docker-cli-parity.md) and [SECURITY.md](../../SECURITY.md).
