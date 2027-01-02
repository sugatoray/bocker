# Compose reference

The Compose file keys, variables and commands that `bocker compose` supports; keys not listed here are outside this release.

## Commands

| Command | What it does |
| --- | --- |
| `config` | Validate and print the project configuration |
| `build` | Build the project's buildable services |
| `pull` | Pull the project's service images |
| `up` | Create and start the services, and show their output (`-d` to run in the background) |
| `run` | Run a one-off command in a new container of a service, after its dependencies |
| `exec` | Run a command in a service's running container |
| `stop`, `restart` | Stop, or stop and start, the services' containers |
| `down` | Stop and remove the project's containers and networks (`--volumes` for volumes too) |
| `ps`, `logs` | List the project's containers, and show their output |

`up` options for tests: `--abort-on-container-exit`, `--abort-on-container-failure` and `--exit-code-from SERVICE`. `up -d --force-recreate` applies edited settings to existing containers. Every option is in the [CLI reference](cli.md#bocker-compose).

## Project options

| Option | Variable | Effect |
| --- | --- | --- |
| `-f FILE` | `COMPOSE_FILE` (a list separated by `:`) | The Compose files; later ones merge over earlier ones |
| `-p NAME` | `COMPOSE_PROJECT_NAME` | The project name (default: the folder's name) |
| `--profile NAME` | `COMPOSE_PROFILES` | Turn on a profile's services, or all with `*` |
| `--env-file FILE` | | Read variables from this file instead of `.env` |

Without `-f`, Bocker looks for `compose.yaml`, `compose.yml`, `docker-compose.yml` and `docker-compose.yaml` in the current folder and then its parents, and merges `compose.override.yml` over it when there is one. `!reset` removes a value from an earlier file and `!override` replaces it instead of merging.

## Service keys

| Key | Notes |
| --- | --- |
| `image`, `build` | |
| `command` | |
| `environment`, `env_file` | `env_file` with `format: raw` is refused |
| `ports` | TCP and UDP; on loopback unless an IP is given or `BOCKER_PUBLISH_ADDRESS` is set |
| `volumes` | Folder binds and named volumes |
| `depends_on` | With `condition: service_started`, `service_healthy` or `service_completed_successfully`, and `required` |
| `networks` | With `aliases` and `ipv4_address` |
| `network_mode` | `none` or `host` |
| `restart` | `no`, `on-failure[:MAX]`, `always`, `unless-stopped` |
| `healthcheck` | `test`, `interval`, `timeout`, `retries`, `start_period`, `disable` |
| `profiles` | |
| `mem_limit`, `cpus`, `pids_limit` | |
| `read_only`, `cap_add`, `cap_drop`, `privileged`, `security_opt` | A `privileged` service, or one that adds `SYS_ADMIN` or `NET_ADMIN`, needs `network_mode: none` or `host` |
| `user`, `group_add` | |
| `dns`, `dns_search`, `dns_opt`, `extra_hosts` | |

## Top-level keys

| Key | Notes |
| --- | --- |
| `services` | |
| `volumes` | Stored as `<project>_<volume>`; `driver_opts: {type: none, o: bind, device: /PATH}` makes a host-folder volume |
| `networks` | A `<project>_default` network is always made; `down` removes the project's networks |
| `x-*` | Extension fields, for YAML anchors and `<<` merge keys |

## Variables

Values come from your shell, then from `.env` beside the Compose file, or from the files you pass with `--env-file`.

| Form | Result |
| --- | --- |
| `${NAME}`, `$NAME` | The value |
| `${NAME:-default}`, `${NAME-default}` | A default when unset or empty, or only when unset |
| `${NAME:?message}`, `${NAME?message}` | An error when unset or empty, or only when unset |
| `${NAME:+value}`, `${NAME+value}` | `value` when set and not empty, or when set |
| `$$` | A literal `$` |

## Not supported

Scaling, `watch`, `events`, `extends`, `include`, `up --wait`, `up --no-deps`, an `init` key, and `depends_on` with `restart: true`.

See also: [6. Run a Compose project](../tutorial/06-run-a-compose-project.md) · [`bocker compose`](cli.md#bocker-compose) · [Networking](../concepts/networking.md)
