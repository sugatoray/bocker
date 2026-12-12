# GAP_CONTEXT.md — Why Each Gap Exists

The *why* behind every entry in `GAP_ANALYSIS.md`: deliberate scope cut, genuine oversight, or technical blocker. Add or remove an entry here in lockstep with `GAP_ANALYSIS.md` — one gap, one reason.

- **Platform packaging**. npm ships prebuilt Linux x86-64 binaries that use Linux namespaces and cgroups. macOS and Windows would need a managed Linux guest and platform-specific release validation.
- **User mapping**. The runtime maps the caller's UID and GID to container root. Images that require other users need broader UID and GID mappings.
- **Registry credential integration**. Bocker exchanges Basic credentials for Bearer tokens when required and saves credentials by registry origin in its own store. External credential helpers and importing Docker client configuration need additional integration.
- **Multi-platform OCI indexes**. Local references currently point to one image config ID. Retaining a full index would require references that can represent several platform variants together.
- **Imported runtime metadata**. Import preserves the Docker image config. Health checks and image-declared mounts require separate container lifecycle and resource handling.
- **Attach detach keys and signals**. Separate streams and terminal resizing are done. The detached monitor stores Docker-style multiplexed frames, and clients resize the workload terminal through procfs, so neither needed a control channel. Foreground clients still own the runtime lifecycle and its terminal, so leaving a foreground run requires handing the runtime to a monitor while it runs. Signal forwarding covers the six signals most interactive workloads handle.
- **Stats accuracy**. A shared cgroup can contain unrelated jobs. Live process counters omit exited tasks and may count shared pages twice. Shared network totals cannot be attributed to one workload.
- **Container copy**. A confined root filesystem view supports stopped containers and regular files in running containers. Live mounts need a separate namespace-aware filesystem view. Xattrs and device nodes need their own compatibility rules.
- **Dockerfile parity**. The builder uses the bundled OCI runtime and snapshots the resulting filesystem. It implements a defined instruction subset without a BuildKit cache.
- **Compose parity**. Compose starts isolated containers with dependency ordering, bind mounts, named volumes, and TCP publishing. Service DNS needs a project networking layer.
- **UDP publishing**. The port relay uses TCP listeners and bidirectional streams. UDP needs datagram forwarding and peer tracking.
