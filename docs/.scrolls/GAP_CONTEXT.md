# GAP_CONTEXT.md — Why Each Gap Exists

The *why* behind every entry in `GAP_ANALYSIS.md`: deliberate scope cut, genuine oversight, or technical blocker. Add or remove an entry here in lockstep with `GAP_ANALYSIS.md` — one gap, one reason.

- **Platform packaging**. npm ships prebuilt Linux x86-64 binaries that use Linux namespaces and cgroups. macOS and Windows would need a managed Linux guest and platform-specific release validation.
- **User mapping**. The runtime maps the caller's UID and GID to container root. Images that require other users need broader UID and GID mappings.
- **Private registries**. The registry client handles anonymous Bearer challenges, but the CLI has no credential input or storage flow.
- **Image references**. The local store resolves tags and full image IDs. Canonical aliases and unique ID prefix matching need a consistent resolver across image commands.
- **Image import options**. Import builds a local single-layer image. URLs need an HTTP download path, `--change` needs image-config instruction parsing, and `--platform` needs explicit platform handling.
- **Image history options**. History displays stored OCI entries. The CLI has no Go-template formatter or platform selection for local histories. The builder flattens its output into a single layer and does not yet record its Dockerfile steps.
- **Dockerfile parity**. The builder uses the bundled OCI runtime and snapshots the resulting filesystem. It implements a defined instruction subset without a BuildKit cache.
- **Compose parity**. Compose starts isolated containers with dependency ordering, bind mounts, named volumes, and TCP publishing. Service DNS needs a project networking layer.
- **UDP publishing**. The port relay uses TCP listeners and bidirectional streams. UDP needs datagram forwarding and peer tracking.
