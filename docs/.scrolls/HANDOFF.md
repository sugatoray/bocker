# HANDOFF.md — Change of Guard

## Current state

Multi-platform images are done, in two parts.

`create` and `run` accept `--platform OS/ARCH[/VARIANT]`. The platform is parsed before anything else, so an invalid value fails without network access. A local image whose config is for another platform counts as missing. The default (`missing`) and `always` pull policies pull the requested platform in its place. `--pull=never`, and an explicit image ID (which has no remote name), fail with Docker's message: "image with reference X was found but does not match the specified platform: wanted P, actual: A". Creation still refuses a platform the host cannot run, because Bocker bundles no emulation. The logic lives in `registry::ensure_image`, which gained a `platform` argument. Compose and builder pass `None`.

`bocker manifest` manages local manifest lists (`src/manifest_list.rs`):

- `create [--amend] [--insecure] LIST MANIFEST...` fetches each image manifest and its config through `registry::fetch_manifest`. It records reference, media type, digest, size and config platform. An existing list needs `--amend`; a manifest list as a source is refused.
- `annotate --os --arch --variant LIST MANIFEST` validates and normalizes the platform through `ImagePlatform::parse`.
- `inspect [--insecure] [LIST] MANIFEST` prints a local list as an index, one entry with two arguments, or else the registry's manifest.
- `push [--purge] [--insecure] LIST` publishes a Docker manifest list when every entry is a Docker manifest, otherwise an OCI index, through `registry::publish_manifest`, and prints the digest. Every entry must be in the list's registry and repository.
- `rm LIST...` deletes lists.

Lists are JSON files in `manifests/<sha256 of normalized name>.json` in the data directory, written atomically under the store lock.

Earlier in this branch:

- `pull --platform` and `search` with catalog fallback.
- Docker credential helpers and config lookup.
- Foreground detach keys and wider signal forwarding.
- Separate output streams and terminal resizing.
- The umask-independent feature tests and the `rust-version` declaration.

## Verification

- `--platform` (Red/Green): two feature tests failed first because `create` and `run` rejected `--platform`. The first draft asked `create` for a foreign platform, which Bocker refuses by design. The test now pulls a foreign platform first, then requests the host platform. It checks the `--pull=never` mismatch, the replacing pull, and that a matching local image is not pulled again. Both tests pass.
- Manifest (Red/Green): two `local_registry` tests failed first because the `manifest` command did not exist. They run against a real Bocker registry and cover:
  - remote inspect;
  - create, and refusal without `--amend`;
  - annotate, including its missing-entry error;
  - local inspect platforms;
  - push with purge, and remote inspect of the published list;
  - a fresh store pulling `--platform linux/arm64` through the list and getting the arm64 image ID;
  - rejection of entries from another repository, and `rm`.

  Both tests pass.
- The full suite passes under umask 022 as a non-root user: 31 standalone (the rust-version test as root, see below), 10 container_files, 15 features, 53 lifecycle, 12 local_registry, 3 oci_archive, 10 registry_push and 5 unit tests.
- In the Cloud container, run tests as a regular user, and unset an `SSL_CERT_FILE` that user cannot read. The rust-version test needs a `cargo` that the test user can run.
- Not verified against Docker Hub, another registry, the bundled runtime or Docker, because the Cloud host blocks namespace mounts. On a Linux guest, check:
  - `bocker manifest inspect alpine` and a manifest push to a disposable Distribution registry.
  - Ctrl+P, Ctrl+Q leaves `bocker run -it alpine sh` running, and the shell still works after `bocker attach`.
  - `stty size` follows a terminal resize.
  - `bocker logs` separates `sh -c 'echo out; echo err >&2'`.

## Open work

Continue the [parity checklist](PLAN.md). The dashboard points at users, health checks and runtime controls. That item is too big for one round. The proposed slices, in order, still wait for the user's choice:

1. **Health checks and restart policies** (recommended first):
   - run the image `HEALTHCHECK` plus the `--health-*` and `--no-healthcheck` flags;
   - report the status in `ps` and `inspect`;
   - add `--restart no|on-failure[:N]|always|unless-stopped`.

   Both build on the detached monitor and test well against the fake runtime.
2. **Resource limits and security flags**: `--memory`, `--cpus`, `--pids-limit`, `--read-only`, `--cap-add`/`--cap-drop`, `--security-opt no-new-privileges`. These are mostly runtime-config generation. Rootless limits need delegated cgroups, which the Cloud host can't verify.
3. **`--user` and groups**: rootless execution maps only the invoking user, as container root. Other user IDs need subordinate ID ranges through `newuidmap` and `/etc/subuid`, so this is a design change.

PR #110 (`claude/funny-gates-pgspc0` into `codex/add_bocker`) has 8 commits. Before it grows further, consider running the manual Linux checks above and merging it, then starting the next slice in a fresh PR.

Open registry follow-ups:

- cross-repository manifest lists, which need blob mounts;
- keeping whole indexes under one local reference;
- `manifest inspect --verbose`;
- identity tokens, and storing logins through helpers.
