# HANDOFF.md — Change of Guard

## Current state

Volumes and mount options are done (`47fff06`), built test-first. Code lives in `src/packages/bocker/src/volumes.rs` (store and `volume` CLI) and `src/packages/bocker/src/containers/mounts.rs` (flag parsing, copy-up, mount points).

- Store layout: `<store>/volumes/<name>/volume.json` plus `_data/`. Directories without `volume.json`, such as the old Compose `volumes/<project>/`, are not volumes; `ls` skips them and `create` refuses their names.
- `create_record` parses every mount (`mounts::plan`) before creating anything, runs `make_spec`, then `attach_mounts`. If attaching fails, volumes it created are removed. `make_spec` no longer handles `-v`, so builder `RUN` steps are unaffected.
- Container records carry `mounts` (`Type`, `Name`, `Source`, `Destination`, `RW`). In-use checks, `rm -v` and `run --rm` cleanup read them. Anonymous volumes carry the `com.docker.volume.anonymous` label.
- Compose `project_volume` creates `<project>_<volume>` with Compose labels and moves legacy data in. `down --volumes` removes project-labelled volumes no container uses.
- `bocker build` now accepts `VOLUME`, through the parser it shares with `--change`.
- Mount sources are bound with plain `bind` options, as before, not `rbind`.

Decision still open from the limits slice: containers start with no capabilities and no-new-privileges, which is stricter than Docker.

## Verification

- Red/Green: three features tests (volume CLI, volume mounts, `--mount`/`--tmpfs`/file binds) and two lifecycle tests (Compose volumes with legacy migration, `run --rm` cleanup) failed first and pass now.
- Full suite under umask 022 as a non-root user: 30 of 31 standalone (the rust-version test passes as root), 10 container_files, 28 features, 64 lifecycle, 12 local_registry, 3 oci_archive, 10 registry_push and 6 unit tests. Clippy shows only the three earlier warnings.
- Not verified with the bundled runtime, because the Cloud host blocks namespace mounts. On a Linux guest, check:
  - `bocker run --rm -v data:/data alpine sh -c 'echo hi > /data/x'`, then `bocker run --rm -v data:/data alpine cat /data/x`;
  - a file bind over an existing image file, such as `-v ./hosts:/etc/hosts:ro`;
  - `--tmpfs /run:size=1m` and `mount | grep /run` inside the container;
  - the earlier checks: `-u 1000 --group-add 44`, `-m 64m`, `--restart on-failure:2` and `--health-cmd true`.

## Open work

- New gaps: only the `local` driver, no `-o` options, `volume update`, bind propagation, SELinux relabeling or `--volumes-from`.
- Container copy, export, diff and commit still read the stored root filesystem and ignore live volume contents.
- The dashboard now points at named networks, service discovery and UDP (next PLAN item).
- PR #110 holds 13 commits. Run the manual Linux checks and merge it before starting the next item in a fresh PR.
- Registry follow-ups: cross-repository manifest lists, whole indexes under one local reference, `manifest inspect --verbose`, identity tokens and storing logins through helpers.
