# GAP_CONTEXT.md — Why Each Gap Exists

The *why* behind every entry in `GAP_ANALYSIS.md`: deliberate scope cut, genuine oversight, or technical blocker. Add or remove an entry here in lockstep with `GAP_ANALYSIS.md` — one gap, one reason.

- **Platform packaging**. npm ships prebuilt Linux x86-64 binaries that use Linux namespaces and cgroups. macOS and Windows would need a managed Linux guest and platform-specific release validation.
- **User mapping**. The runtime maps the caller's UID and GID to container root. Images that require other users need broader UID and GID mappings.
- **Platform selection and catalog search**. A local tag points to one image ID, so pulling another platform replaces the tag, as in Docker. Running a foreign platform needs emulation that Bocker does not bundle, so `create` and `run --platform` wait for multi-platform index support. The OCI catalog lists repository names only, so catalog search cannot report descriptions or stars.
- **Registry credential integration**. Bocker reads Docker's configuration and credential helpers only when a registry challenges and no Bocker login exists, so Docker remains the owner of those credentials. Writing logins through helpers would change Docker's own state, so it is left for an explicit option. Identity tokens need the OAuth refresh-token grant against the token endpoint.
- **Multi-platform OCI indexes**. Local references currently point to one image config ID. Retaining a full index would require references that can represent several platform variants together.
- **Imported runtime metadata**. Import preserves the Docker image config. Health checks and image-declared mounts require separate container lifecycle and resource handling.
- **Signal forwarding**. Foreground TTY runs now launch under the detached monitor and attach, so detach keys work everywhere. The proxy uses a 64-bit pending mask and named signals for `kill`, which covers the standard signals; real-time signals would need a wider mask and offset names. The npm launcher identifies `attach` from its arguments, and recognizing foreground TTY `run` and `start` there would duplicate CLI parsing; with execve, which current Node provides, the native client receives signals directly.
- **Stats accuracy**. A shared cgroup can contain unrelated jobs. Live process counters omit exited tasks and may count shared pages twice. Shared network totals cannot be attributed to one workload.
- **Container copy**. A confined root filesystem view supports stopped containers and regular files in running containers. Live mounts need a separate namespace-aware filesystem view. Xattrs and device nodes need their own compatibility rules.
- **Dockerfile parity**. The builder uses the bundled OCI runtime and snapshots the resulting filesystem. It implements a defined instruction subset without a BuildKit cache.
- **Compose parity**. Compose starts isolated containers with dependency ordering, bind mounts, named volumes, and TCP publishing. Service DNS needs a project networking layer.
- **UDP publishing**. The port relay uses TCP listeners and bidirectional streams. UDP needs datagram forwarding and peer tracking.
