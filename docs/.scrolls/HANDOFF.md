# HANDOFF.md — Change of Guard

## Current state

`pull --platform OS/ARCH[/VARIANT]` (and `image pull`) selects a platform from an image index and checks the config platform. Without the flag, pulls select the host platform. `search` queries Docker Hub (`index.docker.io/v1/search`) or a registry named by a host prefix in the term. It supports `--limit` (1 to 100), `--filter stars=N` and `--filter is-official=BOOL`, `--no-trunc` and Go-template `--format`. A registry that answers 404 to v1 search, including Bocker Registry, is searched through its paginated `_catalog`, matching repository names.

Registry authentication can now use the Docker client configuration. When Bocker has no saved login and a registry challenges, it reads `$DOCKER_CONFIG/config.json` (or `~/.docker/config.json`). It uses the registry's `credHelpers` entry, then `credsStore`, then plaintext `auths`. Helpers run as `docker-credential-<name> get` and are authoritative: "credentials not found" means anonymous. Other helper failures, missing helpers and invalid helper names are reported. Identity tokens are rejected with a hint to run `bocker login`. `login` and `logout` still change only Bocker's own store.

Detach keys now work in foreground TTY sessions. `run -it`, `start -ai` and `attach` accept `--detach-keys`, defaulting to Ctrl+P, Ctrl+Q. A foreground run with both a TTY and stdin starts under the detached monitor and then attaches, so the client can leave without stopping the runtime. On detach, `run` and `start` exit with status 0 and `attach` exits with status 1 after `read escape sequence`. After `run --rm -it` detaches, the container is removed when its workload exits: the client writes a `remove-on-exit` marker and the monitor removes the container after the exit. Foreground runs without a TTY, or without stdin, still run the runtime directly.

Attach clients forward every catchable standard signal except CHLD, PIPE, URG, WINCH and the fault signals. The npm launcher's fallback for Node releases without execve forwards the same set to `attach`. `run` accepts `--sig-proxy`.

Earlier in this branch: detached output keeps separate stdout and stderr streams (`output.frames`), TTY clients resize the workload terminal through `/proc/PID/fd/0`, the feature tests no longer depend on umask 077, and the manifest declares `rust-version = "1.98.1"`.

## Verification

- Search and platforms (Red/Green): six features tests failed first because the `search` command and `pull --platform` did not exist. They cover the table output, filters with limit and format, validation, catalog fallback with pagination, platform selection from an index, and platform errors. All of them pass now. A Bocker Registry search test and unit tests for term splitting and truncation were added after the code. The search table uses Bocker's shared column writer: three spaces of padding and no minimum width, unlike Docker's ten-column minimum.
- Credential helpers (Red/Green): four registry tests failed before the change, covering plaintext `auths`, a per-registry helper ahead of `credsStore` with Bearer auth, `credsStore` with Basic auth, and helper errors. All four pass now. Two guard tests confirm that a Bocker login wins and that anonymous pulls never run a helper. Unit tests cover key normalization and plaintext entries. Registry and local registry tests now set `DOCKER_CONFIG` to a per-test path.
- Red/Green: five new lifecycle tests and two launcher cases failed first. The fallback launcher dropped SIGALRM and SIGPWR, foreground runs did not detach, `start` lacked `--detach-keys`, and the attach client caught only six signals. All of them pass now. A sixth new test guards the exit status of a foreground TTY run.
- The full suite passes under umask 022 as a non-root user: 31 standalone, 10 container_files, 13 features, 53 lifecycle, 10 local_registry, 3 oci_archive, 10 registry_push and 5 unit tests. Lifecycle passed three more runs. All 6 Node launcher tests pass.
- In the Cloud container, run tests as a regular user, and unset an `SSL_CERT_FILE` that user cannot read. The rust-version test needs a `cargo` that the test user can run.
- Not verified against the bundled runtime or Docker, because the Cloud host blocks namespace mounts. On a Linux guest, check:
  - Ctrl+P, Ctrl+Q leaves `bocker run -it alpine sh` running, and the shell still works after `bocker attach`.
  - `stty size` follows a terminal resize.
  - `bocker logs` separates `sh -c 'echo out; echo err >&2'`.
  - Run `terminal_reference.py docker` to confirm that `docker run -it` exits with status 0 on detach.

## Open work

Continue the [parity checklist](PLAN.md). The dashboard points next at multi-platform index management and publishing, and `--platform` for create and run. Consider identity tokens and storing logins through helpers if users need them. Direct Docker `top` comparison still requires a host with working runtime cgroups.
