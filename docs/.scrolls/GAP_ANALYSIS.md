# GAP_ANALYSIS.md — Known Gaps

Concrete list of what is NOT implemented yet, or is a known partial/simplified implementation. One line per gap, terse. Remove a line the moment it's closed — don't mark it done, delete it; `GAP_CONTEXT.md` keeps the historical reasoning if that's ever needed.

- Native release packaging targets Linux x86-64. macOS and Windows lack a Linux VM backend.
- Rootless execution maps only the invoking host user and group to container root.
- Registry login uses Bocker's own credential store. Docker credential helpers and Docker config import remain open.
- Bocker Registry serves loopback HTTP with shared access for all local accounts. Network sharing, per-repository permissions, and garbage collection remain open.
- OCI archive loading selects one platform. Keeping and re-exporting a whole multi-platform index under one reference remains open.
- Imported health checks, volumes, and stop signals are stored as metadata. Automatic health checks, image-declared mounts, and custom stop signals remain open.
- Dockerfile builds support a subset of instructions. BuildKit caching is unavailable.
- Compose supports a subset of service configuration. Service DNS is unavailable.
- Port publishing forwards TCP. UDP forwarding is unavailable.

See `GAP_CONTEXT.md` for the reasoning behind each entry.
