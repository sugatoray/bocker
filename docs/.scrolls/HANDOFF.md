# HANDOFF.md — Change of Guard

## Current state

Two slices landed this session, both test-first:

1. Volumes and mount options (`47fff06`): `volumes.rs` and `containers/mounts.rs`.
2. Networking slice A (`bd06915`): UDP publishing, port ranges, `-P`/`--publish-all` and `--expose`, all in `ports.rs`.

Slice 2 details:

- `Create.publish` is now `Vec<PortSpec>`. Each `-p` value expands to one `Publish` rule per port. `Publish` gained `protocol` (default tcp) and `published_end` (a host range for one container port). Old `publish.json` and `ports.json` files without these fields still read as tcp.
- `ports::rules` merges `-p` rules with `-P` ports from the image's `ExposedPorts` and `--expose`. It skips ports `-p` covers and SCTP. `create_record` writes `publish.json` only without `--network host`.
- The relay binds TCP listeners or UDP sockets before the container starts, trying each port in a host range. After joining the namespace, `UdpRelay` opens one upstream socket per client, at most 128, closing each after 90 idle seconds.
- `port` prints `TARGET/PROTO -> ADDRESS` and accepts `PORT/udp`.
- `image_config::expose` is now shared by the builder, `--change` and `--expose`.

Decisions for the user to revisit:

- `-P` binds loopback, unlike Docker's all-interfaces default. This matches Bocker's `-p` default.
- Containers start with no capabilities and no-new-privileges, which is stricter than Docker.

The user chose not to merge PR #110 yet; it holds 16 commits on `claude/funny-gates-pgspc0`.

## Verification

- Red/Green: two features tests (rules in `publish.json`, invalid specs and Compose) and one lifecycle test (`port` output from a stand-in `ports.json`) failed first. The UDP relay and range unit tests were written with the code, because the relay cannot join namespaces here.
- Full suite under umask 022 as a non-root user: 30 of 31 standalone (the rust-version test passes as root), 10 container_files, 30 features, 65 lifecycle, 12 local_registry, 3 oci_archive, 10 registry_push and 8 unit tests. Clippy shows only the three earlier warnings.
- Not verified with the bundled runtime, because the Cloud host blocks namespace mounts. On a Linux guest, check:
  - `bocker run -d --name dns -p 5353:53/udp alpine nc -lu -p 53`, then `echo hi | nc -u -w1 127.0.0.1 5353`;
  - `-p 8000-8001:80-81` and `-P` with `bocker port`;
  - the volume checks: a named volume persisting across runs, a file bind, `--tmpfs`;
  - the earlier checks: `-u 1000 --group-add 44`, `-m 64m`, `--restart on-failure:2` and `--health-cmd true`.

## Open work

- Next PLAN item (and dashboard "Up next"): networking slice B, which covers rootless named networks, service discovery, connect/disconnect and network inspection. It needs a design for a shared network namespace per network plus a resolver. Only metadata and commands are testable here.
- Gaps: SCTP publishing; volume drivers, options, `volume update`, propagation and `--volumes-from`; container copy, export, diff and commit ignore live volume contents.
- Registry follow-ups: cross-repository manifest lists, whole indexes under one local reference, `manifest inspect --verbose`, identity tokens and storing logins through helpers.
