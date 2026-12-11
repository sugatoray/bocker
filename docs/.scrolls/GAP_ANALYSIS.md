# GAP_ANALYSIS.md — Known Gaps

Concrete list of what is NOT implemented yet, or is a known partial/simplified implementation. One line per gap, terse. Remove a line the moment it's closed — don't mark it done, delete it; `GAP_CONTEXT.md` keeps the historical reasoning if that's ever needed.

- Native release packaging targets Linux x86-64. macOS and Windows lack a Linux VM backend.
- Rootless execution maps only the invoking host user and group to container root.
- Registry pulls support public images. Private registry credentials are outside the current CLI.
- Broader image reference normalization and short image IDs remain open.
- Image import currently accepts local files and stdin for the host Linux architecture. Remote URLs, `--change`, and `--platform` remain open.
- Image history supports table, JSON, and quiet output. Go templates, `--platform`, and Dockerfile build history remain open.
- Dockerfile builds support a subset of instructions. BuildKit caching is unavailable.
- Compose supports a subset of service configuration. Service DNS is unavailable.
- Port publishing forwards TCP. UDP forwarding is unavailable.

See `GAP_CONTEXT.md` for the reasoning behind each entry.
