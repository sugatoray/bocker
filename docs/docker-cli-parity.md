# Docker CLI parity

The baseline is Docker CLI 29.9.2, Compose 2.40.3, and Buildx 0.31.0. The comparison uses local help output for Docker and its command groups, and Bocker 0.3.0's command definitions and tests. A command name in both CLIs does not establish flag, output, exit-code, or API compatibility.

| Area | Docker CLI coverage | Bocker 0.3.0 baseline and remaining work |
| --- | --- | --- |
| Image references | `pull`, `images`, `tag`, `rmi`, `image ls/inspect/rm`, filtering, and multireference operations | Local lookups support Docker Hub aliases and unique short IDs. Image listing supports reference, label, dangling, before, and since filters, and explicit table, JSON, and Go-template output. Batch removal is supported. Docker removal conflict handling and further default output parity remain. |
| Registry and manifests | `login`, `logout`, `pull`, `push`, `search`, and `manifest` management | Password-stdin login, logout, authenticated pulls, and single-platform OCI push are available. Docker credential helpers, search, explicit pull platform selection, and index creation and publication remain. |
| Image archives and history | `load`, `save`, `import`, `history`, and `image prune` | Docker and OCI archive load/save, filesystem import from files, stdin, or HTTP(S), import config changes, and platform-aware history with templates and build steps are available. Local image pruning supports unused images with confirmation, age and label filters, and a reclaimed storage report. |
| Create and run | `create` and `run` with pull policy, entrypoint, env files, health checks, restart policies, users, resources, mounts, platform, and security options | Core entrypoint, env overrides, working directory, TTY, bind mounts, TCP ports, and detach/foreground modes. At baseline images must be loaded or pulled first. Broader flags and behavior need parity. |
| Lifecycle and observation | `attach`, `exec`, `ps`, `inspect`, `logs`, `start`, `stop`, `kill`, `restart`, `pause/unpause`, `rename`, `update`, `wait`, `top`, `stats`, `port`, and removal/pruning | Basic exec, listing, inspection, detached logs with follow, start/stop, non-TTY restart, signaling through `kill`, waiting for recorded exit codes, removal, and port display. TTY restart, remaining lifecycle commands, further log options, broader batch operations, filters, and Docker-compatible output remain. |
| Files and snapshots | `cp`, `diff`, `commit`, `export`, and checkpoint management | `cp` transfers files and directories and streams tar archives through the stored root filesystem. `export` archives that filesystem's current contents to stdout or a file. Live mount copy, extended archive metadata, diff, commit, and checkpoints remain. |
| Networks and ports | Named networks, drivers, IPAM, DNS, connect/disconnect, TCP/UDP/SCTP publishing, and publish-all | Isolated or host networking and explicit TCP forwarding. Missing managed networks, discovery, UDP/SCTP, port ranges, and publish-all. |
| Volumes and mounts | `volume` management, named and anonymous volumes, bind mounts, tmpfs, and driver options | Directory bind mounts and Compose-local named volumes. Missing a general CLI volume store, anonymous volumes, file binds, tmpfs configuration, and nonlocal drivers. |
| Builds | Dockerfile frontend, BuildKit caching, contexts, secrets/SSH, Buildx instances/providers, Bake, multi-platform outputs, and provenance | A local Dockerfile subset, named stages, stage copies, and basic ignore patterns. Full syntax, caching, remote contexts, mounts, builder management, output types, and attestations remain. |
| Compose | Project lifecycle, scaling, one-off commands, service discovery, interpolation, profiles, health checks, events, watch, and registry operations | Config, build, pull, detached up, down, ps, and logs with part of the service spec. Missing broader YAML semantics, networking, attached up, profiles, one-off commands, and most project operations. |
| System and API | Contexts, daemon selection/TLS, Engine API, remote clients, events, disk usage, system prune, plugins, config, and diagnostics | Bocker is a standalone local CLI. Docker-compatible output, client configuration, Engine API, contexts, system housekeeping, plugins, and diagnostics remain. |
| Cluster and platforms | Swarm config, nodes, secrets, services, stacks, and orchestration. Docker CLI also talks to Windows and remote engines | Linux x86-64 rootless runtime and npm package. Cluster management, additional native targets, macOS/Windows guest support, and Windows-container parity remain. |

The [implementation checklist](.scrolls/PLAN.md) orders work by dependency. Validate command behavior, output, and exit codes against Docker before marking an item complete. Registry and local metadata tests should run without a runtime. Lifecycle, networking, and filesystem behavior need a Linux host or guest with working namespace mounts.

Docker references: [CLI](https://docs.docker.com/reference/cli/docker/), [Compose](https://docs.docker.com/reference/cli/docker/compose/), and [Buildx](https://docs.docker.com/reference/cli/docker/buildx/).

## Implemented on the branch

- `run` and `create` now default to pulling missing images. `--pull=always` refreshes a named image and `--pull=never` requires a local image.
- `tag` and `image tag` add a local reference by name or full image ID. `image pull` and `rmi` are available alongside the existing image commands.
- `save` and `image save` export selected local images and tags to a Docker archive through stdout or `-o`.
- `import` and `image import` create Linux images from root filesystem archives supplied as a file, stdin, or HTTP(S) URL. They accept a tag, platform, history message, and Dockerfile config changes.
- `history` and `image history` display recorded OCI history newest first with table, JSON, quiet, and Go-template output. They support platform selection, and built images retain step records and the flattened snapshot.
- Image commands resolve Docker Hub aliases and unique ID prefixes, including tags stored by earlier Bocker versions.
- `load` verifies native OCI image archives and selects a platform. `save --format oci` preserves the image config digest in an OCI layout.
- `login` and `logout` manage registry credentials. `push` publishes a single-platform OCI manifest after its blobs are available in the target repository.
- `registry serve` runs an OCI registry and browser dashboard. It defaults to loopback, supports HTTPS for network sharing, and reads `BOCKER_REGISTRY_PORT`. The dashboard and Distribution API enforce per-repository grants and support authenticated tag deletion. `registry gc` reclaims unreferenced storage with the server stopped and offers a dry run.
