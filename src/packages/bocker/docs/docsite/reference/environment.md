# Environment variables reference

Every environment variable that `bocker` reads, grouped by what it changes; variables marked internal are set by Bocker itself, and you shouldn't set them.

Command-line options always win over variables.

## Data and store

### `BOCKER_HOME`

Bocker's data folder: the store, the registry, logins in the fallback file, and caches. Default: `$XDG_DATA_HOME/bocker`, or `~/.local/share/bocker`. See [Storage](../concepts/storage.md).

### `CRATEPORT_HOME`

Read in place of `BOCKER_HOME` when `BOCKER_HOME` is unset, for data from Crateport, Bocker's former name.

### `XDG_DATA_HOME`

The parent of the default data folder.

### `XDG_RUNTIME_DIR`

Where `bocker system service` puts `bocker/docker.sock`, and `bocker buildkit start` puts `bocker/buildkitd.sock`.

## Containers and networks

### `BOCKER_PUBLISH_ADDRESS`

The listen address for `-p` without an IP, `-P` and Compose `ports`. Default: loopback. Set `0.0.0.0` or `::` to listen on every interface. An IP in a `-p` value always wins.

### `BOCKER_HOST_GATEWAY_IP`

The address that `host-gateway` stands for in `--add-host NAME:host-gateway`. Default: the host's address, found by Bocker.

### `BOCKER_DNS_UPSTREAM`

Upstream DNS resolvers for the embedded resolver, as `IP:PORT`, separated by commas.

### `BOCKER_INIT_BINARY_PATH`

The init program that `--init` runs. Default: Bocker's own binary, mounted at `/sbin/docker-init`.

### `BOCKER_SUBUID_PATH`, `BOCKER_SUBGID_PATH`

Files to read in place of `/etc/subuid` and `/etc/subgid`.

### `BOCKER_CGROUP_ROOT_PATH`

The mount that Bocker checks for cgroup v2. Default: `/sys/fs/cgroup`. For tests.

### `BOCKER_NETWORK_HOLDER_IDLE_MS`, `BOCKER_UDP_FLOW_IDLE_MS`

Idle timeouts, in milliseconds, of the network holder process and of relayed UDP flows.

## Registries and logins

### `BOCKER_CREDENTIAL_STORE`

Where `login` saves passwords: `auto` (the default: the system's credential store, or the file with a warning) or `file` (`registry-auth.json` in the data folder, without a warning).

### `BOCKER_REGISTRY_PORT`

The port of `bocker registry serve`, and where `bocker ui` looks for your registry. Default: `5000`. `--port` wins.

### `DOCKER_CONFIG`

The folder of Docker's `config.json`, which Bocker reads for logins it doesn't have. Default: `~/.docker`.

### `SSL_CERT_FILE`

On Linux, a PEM file of CA certificates to trust, such as a private registry's CA.

## Browser interface

### `BOCKER_UI_PORT`

The port of `bocker ui`. Default: `7070`. `--port` wins.

### `BOCKER_UI_TERMINAL_PATH`

The file with the VM shell's terminal settings, in place of `terminal.json` in the data folder. See [Files and folders](files.md#terminaljson).

## BuildKit

### `BOCKER_BUILDKITD_PATH`, `BOCKER_ROOTLESSKIT_PATH`

The `buildkitd` and `rootlesskit` programs to use. Default: the installed `@bocker/buildkit` package, then `PATH`.

## Compose

### `COMPOSE_FILE`, `COMPOSE_PROJECT_NAME`, `COMPOSE_PROFILES`

The defaults of `-f` (a list separated by `:`), `-p` and `--profile`. See [Compose](compose.md).

## The Bocker VM (macOS and Windows)

### `BOCKER_HOST`

Send every command to another Bocker over the command bridge, as `unix:///PATH` or `vsock://CID:PORT`, instead of running it here or in the VM. Leave it unset for normal use: while it's set, Bocker doesn't start its VM, and `bocker ui` accepts it only when it names this computer's VM.

### `BOCKER_SHARES`

The folders the guest can see, as `HOST=GUEST` pairs separated by `;`, for translating paths. The client sets it for its own VM.

### `BOCKER_VM_IMAGE_SOURCE_TYPE`

Where the VM image comes from: unset (the installed package, else a download), `npm` (the package only), or `default` and `download` (GitHub Releases or your mirror). See [Install behind a firewall](../guides/install-behind-a-firewall.md).

### `BOCKER_VM_IMAGE_URL`

Where to download the VM image, such as an internal mirror.

### `BOCKER_VM_IMAGE_SHA256`

A SHA-256 pin of the VM image's `manifest.json`, for builds made without one built in.

### `BOCKER_MACHINE_DRIVER`

The VM driver (`vfkit` or WSL). It also turns on VM mode on Linux, for tests.

### `BOCKER_MACHINE_START_TIMEOUT`, `BOCKER_MACHINE_STOP_TIMEOUT`

Seconds that `machine start` and `machine stop` wait, with vfkit. Defaults: 120 and 30.

### `BOCKER_VFKIT_PATH`, `BOCKER_WSL_PATH`

Paths to `vfkit` (default: next to the executable, then `PATH`) and `wsl.exe` (default: `PATH`, then `%SystemRoot%\System32`).

## Internal

Set by the launcher, the client or the guest; listed so you recognize them.

| Variable | Set by, for |
| --- | --- |
| `BOCKER_VM_IMAGE_PACKAGE_PATH` | The npm launcher: where the VM image package is |
| `BOCKER_BUILDKIT_PACKAGE_PATH` | The npm launcher: where the BuildKit package is |
| `BOCKER_VM_DOCKER_SOCKET`, `BOCKER_VM_BUILDKIT_SOCKET` | The forwarder and the WSL relay: the guest's sockets |
| `BOCKER_CREDENTIALS_FD` | The guest agent: the connection to the client's credential store |
| `BOCKER_CLIENT_VERSION` | The client: its version, for the guest |
| `BOCKER_STDIN_KEEPER` | Bocker: marks a helper process |

The maintainer guide lists build-time and test variables too: see the [environment variable tables](../../../../../../meta/MAINTAINERS.md#environment-variables).

See also: [Files and folders](files.md) · [CLI reference](cli.md) · [Differences from Docker](../concepts/docker-differences.md)
