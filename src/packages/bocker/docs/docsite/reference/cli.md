# CLI reference

Every command of `bocker` 0.36.0, with the help that `bocker <command> --help` prints; this page is exhaustive and generated, so don't edit it by hand.

Commands and options follow Docker's where Bocker has them. Each command's entry shows its usage, arguments and options, with defaults and accepted values in square brackets. Exit codes are in [Errors and exit codes](errors.md#exit-codes).

> [!NOTE]
> This page is built from the help recorded for the [CLI tour](../../cli-tour/README.md) on 2027-01-01. To refresh it, record the help again (`npm run tour:help -- PATH_TO_BOCKER` at the repository root), then `npm run docs:cli`.

## Commands

| Command | What it does |
| --- | --- |
| [`pull`](#bocker-pull) | Pull a compatible image from an OCI registry |
| [`push`](#bocker-push) | Push a tagged local image to an OCI registry |
| [`search`](#bocker-search) | Search Docker Hub or a registry for repositories |
| [`login`](#bocker-login) | Log in to an OCI registry |
| [`manifest`](#bocker-manifest) | Create, annotate and push multi-platform manifest lists |
| [`registry`](#bocker-registry) | Serve and manage a local container registry |
| [`logout`](#bocker-logout) | Remove saved credentials for an OCI registry |
| [`build`](#bocker-build) | Build an image from a Dockerfile and a local context |
| [`compose`](#bocker-compose) | Manage a Compose project |
| [`builder`](#bocker-builder) | Manage the build cache |
| [`buildkit`](#bocker-buildkit) | Find and manage rootless BuildKit for docker build |
| [`port`](#bocker-port) | Show the published ports for a running container |
| [`events`](#bocker-events) | Show events from the store: containers, images, networks and volumes |
| [`system`](#bocker-system) | Manage Bocker as a service |
| [`version`](#bocker-version) | Show the versions of the Bocker client and engine |
| [`info`](#bocker-info) | Show the engine's settings and what the store holds |
| [`machine`](#bocker-machine) | Manage the Linux VM that Bocker on macOS and Windows runs containers in |
| [`ui`](#bocker-ui) | Open the browser interface for this computer's containers |
| [`load`](#bocker-load) | Load a Docker archive or OCI image layout from a file or stdin |
| [`save`](#bocker-save) | Export local images as a Docker or OCI archive |
| [`import`](#bocker-import) | Create an image from a root filesystem archive |
| [`history`](#bocker-history) | Show the recorded history of an image |
| [`images`](#bocker-images) | List imported images |
| [`network`](#bocker-network) | Manage networks |
| [`volume`](#bocker-volume) | Manage volumes |
| [`image`](#bocker-image) | Manage images |
| [`tag`](#bocker-tag) | Create a local tag that refers to an existing image |
| [`rmi`](#bocker-rmi) | Remove one or more local images or tags |
| [`create`](#bocker-create) | Create a container without starting it |
| [`update`](#bocker-update) | Change container resource limits and restart policies |
| [`cp`](#bocker-cp) | Copy files between a container and the local filesystem |
| [`top`](#bocker-top) | List a container's processes |
| [`stats`](#bocker-stats) | Display container resource usage |
| [`attach`](#bocker-attach) | Connect to a detached container |
| [`rename`](#bocker-rename) | Change a container name without restarting it |
| [`pause`](#bocker-pause) | Freeze all processes in one or more running containers |
| [`unpause`](#bocker-unpause) | Resume processes in one or more paused containers |
| [`commit`](#bocker-commit) | Create an image from a container's changes |
| [`diff`](#bocker-diff) | Inspect changes to a container's filesystem |
| [`export`](#bocker-export) | Export a container's filesystem as a tar archive |
| [`container`](#bocker-container) | Manage containers |
| [`run`](#bocker-run) | Create and start a container |
| [`workspace`](#bocker-workspace) | Run with the current directory mounted at /workspace |
| [`start`](#bocker-start) | Start existing containers |
| [`stop`](#bocker-stop) | Send a stop signal and wait before forcing shutdown |
| [`restart`](#bocker-restart) | Stop and start one or more containers |
| [`rm`](#bocker-rm) | Remove containers |
| [`kill`](#bocker-kill) | Send a signal to one or more running containers |
| [`wait`](#bocker-wait) | Wait for containers and print their exit codes |
| [`ps`](#bocker-ps) | List containers |
| [`inspect`](#bocker-inspect) | Show details of containers, images, networks and volumes |
| [`exec`](#bocker-exec) | Execute a command in a running container |
| [`logs`](#bocker-logs) | Read stdout and stderr captured from a detached container |

## `bocker`

Build and run Linux container images with Bocker

```text
Build and run Linux container images with Bocker

Usage: bocker <COMMAND>

Commands:
  pull       Pull a compatible image from an OCI registry
  push       Push a tagged local image to an OCI registry
  search     Search Docker Hub or a registry for repositories
  login      Log in to an OCI registry
  manifest   Create, annotate and push multi-platform manifest lists
  registry   Serve and manage a local container registry
  logout     Remove saved credentials for an OCI registry
  build      Build an image from a Dockerfile and a local context
  compose    Manage a Compose project
  builder    Manage the build cache
  buildkit   Find and manage rootless BuildKit for docker build
  port       Show the published ports for a running container
  events     Show events from the store: containers, images, networks and volumes
  system     Manage Bocker as a service
  version    Show the versions of the Bocker client and engine
  info       Show the engine's settings and what the store holds
  machine    Manage the Linux VM that Bocker on macOS and Windows runs containers in
  ui         Open the browser interface for this computer's containers
  load       Load a Docker archive or OCI image layout from a file or stdin
  save       Export local images as a Docker or OCI archive
  import     Create an image from a root filesystem archive
  history    Show the recorded history of an image
  images     List imported images
  network    Manage networks
  volume     Manage volumes
  image      Manage images
  tag        Create a local tag that refers to an existing image
  rmi        Remove one or more local images or tags
  create     Create a container without starting it
  update     Change container resource limits and restart policies
  cp         Copy files between a container and the local filesystem
  top        List a container's processes
  stats      Display container resource usage
  attach     Connect to a detached container
  rename     Change a container name without restarting it
  pause      Freeze all processes in one or more running containers
  unpause    Resume processes in one or more paused containers
  commit     Create an image from a container's changes
  diff       Inspect changes to a container's filesystem
  export     Export a container's filesystem as a tar archive
  container  Manage containers
  run        Create and start a container
  workspace  Run with the current directory mounted at /workspace
  start      Start existing containers
  stop       Send a stop signal and wait before forcing shutdown
  restart    Stop and start one or more containers
  rm         Remove containers
  kill       Send a signal to one or more running containers
  wait       Wait for containers and print their exit codes
  ps         List containers
  inspect    Show details of containers, images, networks and volumes
  exec       Execute a command in a running container
  logs       Read stdout and stderr captured from a detached container
  help       Print this message or the help of the given subcommand(s)

Options:
  -h, --help     Print help
  -V, --version  Print version
```

## `bocker pull`

Pull a compatible image from an OCI registry.

```text
Pull a compatible image from an OCI registry

Usage: bocker pull [OPTIONS] <IMAGE>

Arguments:
  <IMAGE>  

Options:
      --insecure-registry    
      --platform <PLATFORM>  Select OS/ARCH[/VARIANT] from a multi-platform image
  -h, --help                 Print help
```

## `bocker push`

Push a tagged local image to an OCI registry.

```text
Push a tagged local image to an OCI registry

Usage: bocker push [OPTIONS] <IMAGE>

Arguments:
  <IMAGE>  

Options:
      --insecure-registry  
  -h, --help               Print help
```

## `bocker search`

Search Docker Hub or a registry for repositories.

```text
Search Docker Hub or a registry for repositories

Usage: bocker search [OPTIONS] <TERM>

Arguments:
  <TERM>  Search term, optionally prefixed by a registry host

Options:
      --limit <LIMIT>      Maximum number of results, from 1 to 100 [default: 25]
  -f, --filter <FILTER>    Filter results: stars=N or is-official=true|false
      --format <FORMAT>    Format output with a Go template, or table TEMPLATE for columns
      --no-trunc           Show full descriptions
      --insecure-registry  Allow plain HTTP for a loopback registry
  -h, --help               Print help
```

## `bocker login`

Log in to an OCI registry.

```text
Log in to an OCI registry

Usage: bocker login [OPTIONS] --username <USERNAME> [REGISTRY]

Arguments:
  [REGISTRY]  [default: docker.io]

Options:
  -u, --username <USERNAME>  
      --password-stdin       
      --insecure-registry    
  -h, --help                 Print help
```

## `bocker manifest`

Create, annotate and push multi-platform manifest lists.

Subcommands: [`create`](#bocker-manifest-create) · [`inspect`](#bocker-manifest-inspect) · [`annotate`](#bocker-manifest-annotate) · [`push`](#bocker-manifest-push) · [`rm`](#bocker-manifest-rm)

```text
Create, annotate and push multi-platform manifest lists

Usage: bocker manifest <COMMAND>

Commands:
  create    Create a local manifest list from manifests in a registry
  inspect   Show a local manifest list, one of its entries, or a registry manifest
  annotate  Set the platform of an entry in a local manifest list
  push      Publish a local manifest list to its registry
  rm        Delete local manifest lists
  help      Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

### `bocker manifest create`

Create a local manifest list from manifests in a registry.

```text
Create a local manifest list from manifests in a registry

Usage: bocker manifest create [OPTIONS] <LIST> <MANIFESTS>...

Arguments:
  <LIST>          
  <MANIFESTS>...  

Options:
  -a, --amend     Add to or replace entries of an existing local list
      --insecure  Allow plain HTTP for a loopback registry
  -h, --help      Print help
```

### `bocker manifest inspect`

Show a local manifest list, one of its entries, or a registry manifest.

```text
Show a local manifest list, one of its entries, or a registry manifest

Usage: bocker manifest inspect [OPTIONS] <[MANIFEST_LIST] MANIFEST>...

Arguments:
  <[MANIFEST_LIST] MANIFEST>...  

Options:
      --insecure  Allow plain HTTP for a loopback registry
  -h, --help      Print help
```

### `bocker manifest annotate`

Set the platform of an entry in a local manifest list.

```text
Set the platform of an entry in a local manifest list

Usage: bocker manifest annotate [OPTIONS] <LIST> <MANIFEST>

Arguments:
  <LIST>      
  <MANIFEST>  

Options:
      --os <OS>            
      --arch <ARCH>        
      --variant <VARIANT>  
  -h, --help               Print help
```

### `bocker manifest push`

Publish a local manifest list to its registry.

```text
Publish a local manifest list to its registry

Usage: bocker manifest push [OPTIONS] <LIST>

Arguments:
  <LIST>  

Options:
  -p, --purge     Remove the local list after publishing it
      --insecure  Allow plain HTTP for a loopback registry
  -h, --help      Print help
```

### `bocker manifest rm`

Delete local manifest lists.

```text
Delete local manifest lists

Usage: bocker manifest rm <LISTS>...

Arguments:
  <LISTS>...  

Options:
  -h, --help  Print help
```

## `bocker registry`

Serve and manage a local container registry.

Subcommands: [`serve`](#bocker-registry-serve) · [`https`](#bocker-registry-https) · [`gc`](#bocker-registry-gc) · [`user`](#bocker-registry-user)

```text
Serve and manage a local container registry

Usage: bocker registry <COMMAND>

Commands:
  serve  Start the local registry in the foreground
  https  Manage this computer's certificate for a local registry over HTTPS
  gc     Reclaim unreferenced registry content while the registry is stopped
  user   Manage local registry accounts
  help   Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

### `bocker registry serve`

Start the local registry in the foreground.

```text
Start the local registry in the foreground

Usage: bocker registry serve [OPTIONS]

Options:
      --port <PORT>          Registry port [env: BOCKER_REGISTRY_PORT=] [default: 5000]
      --listen <LISTEN>      IP address to bind. Non-loopback addresses require TLS [default: 127.0.0.1]
      --tls-cert <TLS_CERT>  PEM certificate chain with the server certificate first
      --tls-key <TLS_KEY>    PEM private key for the server certificate
      --https                Serve over HTTPS, with the certificate of `registry https setup`
  -h, --help                 Print help
```

### `bocker registry https`

Manage this computer's certificate for a local registry over HTTPS.

Subcommands: [`setup`](#bocker-registry-https-setup) · [`status`](#bocker-registry-https-status) · [`remove`](#bocker-registry-https-remove)

```text
Manage this computer's certificate for a local registry over HTTPS

Usage: bocker registry https <COMMAND>

Commands:
  setup   Make a certificate for this computer, and trust it after you agree
  status  Show the certificate, and what on this computer trusts it
  remove  Stop trusting the certificate, and delete it
  help    Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

### `bocker registry https setup`

Make a certificate for this computer, and trust it after you agree.

```text
Make a certificate for this computer, and trust it after you agree

Usage: bocker registry https setup [OPTIONS]

Options:
      --yes       Trust the certificate without asking
      --no-trust  Make the certificate, and leave the trusted ones as they are
  -h, --help      Print help
```

### `bocker registry https status`

Show the certificate, and what on this computer trusts it.

```text
Show the certificate, and what on this computer trusts it

Usage: bocker registry https status

Options:
  -h, --help  Print help
```

### `bocker registry https remove`

Stop trusting the certificate, and delete it.

```text
Stop trusting the certificate, and delete it

Usage: bocker registry https remove

Options:
  -h, --help  Print help
```

### `bocker registry gc`

Reclaim unreferenced registry content while the registry is stopped.

```text
Reclaim unreferenced registry content while the registry is stopped

Usage: bocker registry gc [OPTIONS]

Options:
      --dry-run  Report reclaimable blobs and bytes without deleting them
  -h, --help     Print help
```

### `bocker registry user`

Manage local registry accounts.

Subcommands: [`add`](#bocker-registry-user-add) · [`password`](#bocker-registry-user-password) · [`grant`](#bocker-registry-user-grant) · [`revoke`](#bocker-registry-user-revoke)

```text
Manage local registry accounts

Usage: bocker registry user <COMMAND>

Commands:
  add       Add a user or replace their password
  password  Replace the password of an existing user
  grant     Grant a role for one repository
  revoke    Remove a user's role for one repository
  help      Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

### `bocker registry user add`

Add a user or replace their password.

```text
Add a user or replace their password

Usage: bocker registry user add [OPTIONS] <USERNAME>

Arguments:
  <USERNAME>  

Options:
      --password-stdin  
  -h, --help            Print help
```

### `bocker registry user password`

Replace the password of an existing user.

```text
Replace the password of an existing user

Usage: bocker registry user password [OPTIONS] <USERNAME>

Arguments:
  <USERNAME>  

Options:
      --password-stdin  
  -h, --help            Print help
```

### `bocker registry user grant`

Grant a role for one repository.

```text
Grant a role for one repository

Usage: bocker registry user grant --role <ROLE> <USERNAME> <REPOSITORY>

Arguments:
  <USERNAME>
          

  <REPOSITORY>
          

Options:
      --role <ROLE>
          Possible values:
          - read:  Pull images and view repository metadata
          - write: Pull and push images
          - admin: Pull, push, and delete tags

  -h, --help
          Print help (see a summary with '-h')
```

### `bocker registry user revoke`

Remove a user's role for one repository.

```text
Remove a user's role for one repository

Usage: bocker registry user revoke <USERNAME> <REPOSITORY>

Arguments:
  <USERNAME>    
  <REPOSITORY>  

Options:
  -h, --help  Print help
```

## `bocker logout`

Remove saved credentials for an OCI registry.

```text
Remove saved credentials for an OCI registry

Usage: bocker logout [REGISTRY]

Arguments:
  [REGISTRY]  [default: docker.io]

Options:
  -h, --help  Print help
```

## `bocker build`

Build an image from a Dockerfile and a local context.

```text
Build an image from a Dockerfile and a local context

Usage: bocker build [OPTIONS] <CONTEXT>

Arguments:
  <CONTEXT>  

Options:
  -t, --tag <TAG>                Name the image (repeat for several names; without it the image is stored untagged)
      --target <TARGET>          Build only up to this stage (`FROM ... AS STAGE`)
      --label <KEY=VALUE>        Set an image label: KEY=VALUE
  -f, --file <FILE>              
      --build-arg <KEY=VALUE>    Set a build argument: KEY=VALUE, or KEY to take its value from the environment
      --network <NETWORK>        [default: none] [possible values: none, host]
      --secret <id=ID,src=PATH>  Give `RUN --mount=type=secret` a secret: id=ID with src=PATH or env=VAR
      --ssh <default|ID=SOCKET>  Give `RUN --mount=type=ssh` an SSH agent: default (SSH_AUTH_SOCK) or ID=SOCKET
      --no-cache                 Run every step again instead of using the results of earlier builds
  -h, --help                     Print help
```

## `bocker compose`

Manage a Compose project.

Subcommands: [`config`](#bocker-compose-config) · [`build`](#bocker-compose-build) · [`pull`](#bocker-compose-pull) · [`up`](#bocker-compose-up) · [`run`](#bocker-compose-run) · [`exec`](#bocker-compose-exec) · [`stop`](#bocker-compose-stop) · [`restart`](#bocker-compose-restart) · [`down`](#bocker-compose-down) · [`ps`](#bocker-compose-ps) · [`logs`](#bocker-compose-logs)

```text
Manage a Compose project

Usage: bocker compose [OPTIONS] <COMMAND>

Commands:
  config   Validate and print the project configuration
  build    Build the project's buildable services
  pull     Pull the project's service images
  up       Create and start the services, and show their output
  run      Run a one-off command in a new container of a service
  exec     Run a command in a service's running container
  stop     Stop the services without removing their containers
  restart  Stop the services' containers and start them again
  down     Stop and remove the project's containers
  ps       List the project's containers
  logs     Display service output
  help     Print this message or the help of the given subcommand(s)

Options:
  -f, --file <FILE>                  Read the project from FILE; repeat it to merge later files over it
  -p, --project-name <PROJECT_NAME>  
      --env-file <FILE>              Read variables from FILE instead of the project's .env file
      --profile <NAME>               Turn on the services of a profile, or of all of them with *
  -h, --help                         Print help
```

### `bocker compose config`

Validate and print the project configuration.

```text
Validate and print the project configuration

Usage: bocker compose config [OPTIONS]

Options:
  -f, --file <FILE>                  Read the project from FILE; repeat it to merge later files over it
  -p, --project-name <PROJECT_NAME>  
      --env-file <FILE>              Read variables from FILE instead of the project's .env file
      --profile <NAME>               Turn on the services of a profile, or of all of them with *
  -h, --help                         Print help
```

### `bocker compose build`

Build the project's buildable services.

```text
Build the project's buildable services

Usage: bocker compose build [OPTIONS]

Options:
  -f, --file <FILE>                  Read the project from FILE; repeat it to merge later files over it
  -p, --project-name <PROJECT_NAME>  
      --env-file <FILE>              Read variables from FILE instead of the project's .env file
      --profile <NAME>               Turn on the services of a profile, or of all of them with *
  -h, --help                         Print help
```

### `bocker compose pull`

Pull the project's service images.

```text
Pull the project's service images

Usage: bocker compose pull [OPTIONS]

Options:
  -f, --file <FILE>                  Read the project from FILE; repeat it to merge later files over it
  -p, --project-name <PROJECT_NAME>  
      --env-file <FILE>              Read variables from FILE instead of the project's .env file
      --profile <NAME>               Turn on the services of a profile, or of all of them with *
  -h, --help                         Print help
```

### `bocker compose up`

Create and start the services, and show their output.

```text
Create and start the services, and show their output

Usage: bocker compose up [OPTIONS] [SERVICES]...

Arguments:
  [SERVICES]...  

Options:
  -d, --detach                       Leave the containers running in the background
  -f, --file <FILE>                  Read the project from FILE; repeat it to merge later files over it
      --build                        
  -p, --project-name <PROJECT_NAME>  
      --env-file <FILE>              Read variables from FILE instead of the project's .env file
      --force-recreate               
      --abort-on-container-exit      Stop every container when one ends, and exit with its status
      --profile <NAME>               Turn on the services of a profile, or of all of them with *
      --abort-on-container-failure   Stop every container when one fails, and exit with its status
      --exit-code-from <SERVICE>     Exit with this service's status; implies --abort-on-container-exit
      --attach <SERVICE>             Show the output of this service only; may be repeated
      --attach-dependencies          Show the output of the named services' dependencies too
      --no-attach <SERVICE>          Don't show the output of this service; may be repeated
      --no-log-prefix                Show output without the container's name before each line
  -t, --timeout <TIMEOUT>            Seconds before SIGKILL when an attached up stops its containers
  -h, --help                         Print help
```

### `bocker compose run`

Run a one-off command in a new container of a service.

```text
Run a one-off command in a new container of a service

Usage: bocker compose run [OPTIONS] <SERVICE> [COMMAND]...

Arguments:
  <SERVICE>     
  [COMMAND]...  

Options:
  -f, --file <FILE>
          Read the project from FILE; repeat it to merge later files over it
      --build
          Build the service's image first
      --cap-add <CAP_ADD>
          
      --env-file <FILE>
          Read variables from FILE instead of the project's .env file
      --cap-drop <CAP_DROP>
          
      --profile <NAME>
          Turn on the services of a profile, or of all of them with *
  -d, --detach
          Leave the container running in the background and print its name
      --entrypoint <ENTRYPOINT>
          Replace the entrypoint, and drop the service's command
  -e, --env <KEY[=VALUE]>
          Set a variable; without a value, take it from the project's variables
      --env-from-file <FILE>
          Read variables from a file, below those of -e
  -l, --label <KEY=VALUE>
          
      --name <NAME>
          Name the container
      --no-deps
          Don't start the services that this one depends on
  -p, --publish <PORT>
          Publish a port of the container
  -P, --service-ports
          Publish the service's ports, which are left out by default
      --pull <PULL>
          [default: missing] [possible values: always, missing, never]
      --rm
          Remove the container when the command ends
  -T, --no-tty
          Don't allocate a terminal (default when there is none) [alias: --no-TTY]
      --use-aliases
          Give the container the service's names on its networks
  -u, --user <USER[:GROUP]>
          
  -v, --volume <[SOURCE:]TARGET[:OPTIONS]>
          Mount another volume or folder
  -w, --workdir <WORKDIR>
          
  -h, --help
          Print help
```

### `bocker compose exec`

Run a command in a service's running container.

```text
Run a command in a service's running container

Usage: bocker compose exec [OPTIONS] <SERVICE> <COMMAND>...

Arguments:
  <SERVICE>     
  <COMMAND>...  

Options:
  -d, --detach                       Run the command in the background
  -f, --file <FILE>                  Read the project from FILE; repeat it to merge later files over it
  -e, --env <KEY[=VALUE]>            Set a variable; without a value, take it from the project's variables
  -p, --project-name <PROJECT_NAME>  
      --env-file <FILE>              Read variables from FILE instead of the project's .env file
      --profile <NAME>               Turn on the services of a profile, or of all of them with *
  -T, --no-tty                       Don't allocate a terminal (default when there is none) [alias: --no-TTY]
  -u, --user <USER[:GROUP]>          
  -w, --workdir <WORKDIR>            
  -h, --help                         Print help
```

### `bocker compose stop`

Stop the services without removing their containers.

```text
Stop the services without removing their containers

Usage: bocker compose stop [OPTIONS] [SERVICES]...

Arguments:
  [SERVICES]...  

Options:
  -f, --file <FILE>                  Read the project from FILE; repeat it to merge later files over it
  -t, --timeout <TIMEOUT>            Seconds before SIGKILL. Use -1 for an indefinite wait
  -p, --project-name <PROJECT_NAME>  
      --env-file <FILE>              Read variables from FILE instead of the project's .env file
      --profile <NAME>               Turn on the services of a profile, or of all of them with *
  -h, --help                         Print help
```

### `bocker compose restart`

Stop the services' containers and start them again.

```text
Stop the services' containers and start them again

Usage: bocker compose restart [OPTIONS] [SERVICES]...

Arguments:
  [SERVICES]...  

Options:
  -f, --file <FILE>                  Read the project from FILE; repeat it to merge later files over it
  -t, --timeout <TIMEOUT>            Seconds before SIGKILL. Use -1 for an indefinite wait
  -p, --project-name <PROJECT_NAME>  
      --env-file <FILE>              Read variables from FILE instead of the project's .env file
      --profile <NAME>               Turn on the services of a profile, or of all of them with *
  -h, --help                         Print help
```

### `bocker compose down`

Stop and remove the project's containers.

```text
Stop and remove the project's containers

Usage: bocker compose down [OPTIONS]

Options:
  -f, --file <FILE>                  Read the project from FILE; repeat it to merge later files over it
  -v, --volumes                      
  -p, --project-name <PROJECT_NAME>  
      --env-file <FILE>              Read variables from FILE instead of the project's .env file
      --profile <NAME>               Turn on the services of a profile, or of all of them with *
  -h, --help                         Print help
```

### `bocker compose ps`

List the project's containers.

```text
List the project's containers

Usage: bocker compose ps [OPTIONS]

Options:
  -f, --file <FILE>                  Read the project from FILE; repeat it to merge later files over it
  -p, --project-name <PROJECT_NAME>  
      --env-file <FILE>              Read variables from FILE instead of the project's .env file
      --profile <NAME>               Turn on the services of a profile, or of all of them with *
  -h, --help                         Print help
```

### `bocker compose logs`

Display service output.

```text
Display service output

Usage: bocker compose logs [OPTIONS] [SERVICES]...

Arguments:
  [SERVICES]...  

Options:
  -f, --file <FILE>                  Read the project from FILE; repeat it to merge later files over it
  -p, --project-name <PROJECT_NAME>  
      --env-file <FILE>              Read variables from FILE instead of the project's .env file
      --profile <NAME>               Turn on the services of a profile, or of all of them with *
  -h, --help                         Print help
```

## `bocker builder`

Manage the build cache.

Subcommands: [`prune`](#bocker-builder-prune)

```text
Manage the build cache

Usage: bocker builder <COMMAND>

Commands:
  prune  Remove build cache
  help   Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

### `bocker builder prune`

Remove build cache.

```text
Remove build cache

Usage: bocker builder prune [OPTIONS]

Options:
  -a, --all              Remove all build cache (the same as without it: Bocker removes all the cache no build is using)
  -f, --force            Skip the confirmation prompt
      --filter <FILTER>  Limit what is removed: until=TIME, id=ID
  -h, --help             Print help
```

## `bocker buildkit`

Find and manage rootless BuildKit for docker build.

Subcommands: [`info`](#bocker-buildkit-info) · [`start`](#bocker-buildkit-start) · [`stop`](#bocker-buildkit-stop) · [`serve`](#bocker-buildkit-serve)

```text
Find and manage rootless BuildKit for docker build

Usage: bocker buildkit <COMMAND>

Commands:
  info   Show which buildkitd and rootlesskit Bocker uses, and their versions
  start  Start rootless buildkitd in the background
  stop   Stop the buildkitd that start began
  serve  Listen on BuildKit's socket and start buildkitd on the first connection (also under systemd socket activation)
  help   Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

### `bocker buildkit info`

Show which buildkitd and rootlesskit Bocker uses, and their versions.

```text
Show which buildkitd and rootlesskit Bocker uses, and their versions

Usage: bocker buildkit info

Options:
  -h, --help  Print help
```

### `bocker buildkit start`

Start rootless buildkitd in the background.

```text
Start rootless buildkitd in the background

Usage: bocker buildkit start

Options:
  -h, --help  Print help
```

### `bocker buildkit stop`

Stop the buildkitd that start began.

```text
Stop the buildkitd that start began

Usage: bocker buildkit stop

Options:
  -h, --help  Print help
```

### `bocker buildkit serve`

Listen on BuildKit's socket and start buildkitd on the first connection (also under systemd socket activation).

```text
Listen on BuildKit's socket and start buildkitd on the first connection (also under systemd socket activation)

Usage: bocker buildkit serve [OPTIONS]

Options:
      --idle-timeout <DURATION>  Stop buildkitd and exit after this long with no open connections (such as 10m)
  -H, --host <HOST>              Serve on unix:///PATH or, in the Bocker VM, vsock://:PORT instead of BuildKit's socket (no buildx builder is registered)
      --forward <ADDRESS>        Relay each connection to BuildKit at unix:///PATH or vsock://CID:PORT, such as the Bocker VM's (default with BOCKER_HOST=vsock://CID:PORT: vsock://CID:2376)
  -h, --help                     Print help
```

## `bocker port`

Show the published ports for a running container.

```text
Show the published ports for a running container

Usage: bocker port <NAME> [PORT]

Arguments:
  <NAME>  
  [PORT]  

Options:
  -h, --help  Print help
```

## `bocker events`

Show events from the store: containers, images, networks and volumes.

```text
Show events from the store: containers, images, networks and volumes

Usage: bocker events [OPTIONS]

Options:
      --since <SINCE>    Show events created since this time: a Unix timestamp, an RFC 3339 date and time, or a duration before now such as 10m
      --until <UNTIL>    Stream events until this time, in the same forms as --since
  -f, --filter <FILTER>  Filter events (key=value), as in docker events
      --format <FORMAT>  json, or a Go template
  -h, --help             Print help
```

## `bocker system`

Manage Bocker as a service.

Subcommands: [`service`](#bocker-system-service) · [`events`](#bocker-system-events) · [`info`](#bocker-system-info) · [`df`](#bocker-system-df) · [`prune`](#bocker-system-prune)

```text
Manage Bocker as a service

Usage: bocker system <COMMAND>

Commands:
  service  Serve the Docker Engine API on a Unix socket for Docker clients
  events   Show events from the store, as docker system events does
  info     Show the engine's settings and what the store holds
  df       Show the disk space that images, containers, volumes and caches use
  prune    Remove stopped containers, unused networks, images and build cache
  help     Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

### `bocker system service`

Serve the Docker Engine API on a Unix socket for Docker clients.

```text
Serve the Docker Engine API on a Unix socket for Docker clients

Usage: bocker system service [OPTIONS]

Options:
  -H, --host <HOST>              unix:///PATH (default: $XDG_RUNTIME_DIR/bocker/docker.sock), or vsock://:PORT in the Bocker VM; repeat to serve on several
      --forward <ADDRESS>        Relay each connection to the Engine API at unix:///PATH or vsock://CID:PORT, such as the Bocker VM's (default with BOCKER_HOST=vsock://CID:PORT: vsock://CID:2375)
      --idle-timeout <DURATION>  Exit after this long with no open connections (such as 10m), for socket activation
      --install                  Install and enable systemd user units that start the service on demand (idle timeout 10m unless given)
      --uninstall                Disable and remove the systemd user units
  -h, --help                     Print help
```

### `bocker system events`

Show events from the store, as docker system events does.

```text
Show events from the store, as docker system events does

Usage: bocker system events [OPTIONS]

Options:
      --since <SINCE>    Show events created since this time: a Unix timestamp, an RFC 3339 date and time, or a duration before now such as 10m
      --until <UNTIL>    Stream events until this time, in the same forms as --since
  -f, --filter <FILTER>  Filter events (key=value), as in docker events
      --format <FORMAT>  json, or a Go template
  -h, --help             Print help
```

### `bocker system info`

Show the engine's settings and what the store holds.

```text
Show the engine's settings and what the store holds

Usage: bocker system info [OPTIONS]

Options:
  -f, --format <FORMAT>  Output JSON (json) or a Go template's text
  -h, --help             Print help
```

### `bocker system df`

Show the disk space that images, containers, volumes and caches use.

```text
Show the disk space that images, containers, volumes and caches use

Usage: bocker system df [OPTIONS]

Options:
  -v, --verbose          Show each image, container, volume and build cache
      --format <FORMAT>  Output a table, a table of a Go template (table TEMPLATE), JSON, or a Go template's text
  -h, --help             Print help
```

### `bocker system prune`

Remove stopped containers, unused networks, images and build cache.

```text
Remove stopped containers, unused networks, images and build cache

Usage: bocker system prune [OPTIONS]

Options:
  -a, --all              Remove all unused images, not only untagged ones
  -f, --force            Skip the confirmation prompt
      --volumes          Also remove unused anonymous volumes
      --filter <FILTER>  Limit what is removed by creation time or labels (until=, label=, label!=)
  -h, --help             Print help
```

## `bocker version`

Show the versions of the Bocker client and engine.

```text
Show the versions of the Bocker client and engine

Usage: bocker version [OPTIONS]

Options:
  -f, --format <FORMAT>  Output JSON (json) or a Go template's text
  -h, --help             Print help
```

## `bocker info`

Show the engine's settings and what the store holds.

```text
Show the engine's settings and what the store holds

Usage: bocker info [OPTIONS]

Options:
  -f, --format <FORMAT>  Output JSON (json) or a Go template's text
  -h, --help             Print help
```

## `bocker machine`

Manage the Linux VM that Bocker on macOS and Windows runs containers in.

Subcommands: [`fetch`](#bocker-machine-fetch) · [`start`](#bocker-machine-start) · [`stop`](#bocker-machine-stop) · [`status`](#bocker-machine-status) · [`rm`](#bocker-machine-rm)

```text
Manage the Linux VM that Bocker on macOS and Windows runs containers in

Usage: bocker machine <COMMAND>

Commands:
  fetch   Download (or copy from the npm VM image package) and check the VM image for this Bocker
  start   Start the Bocker VM, creating it on first use
  stop    Stop the Bocker VM
  status  Show the Bocker VM's state and settings
  rm      Remove the Bocker VM and its data disk (the downloaded image stays)
  help    Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

### `bocker machine fetch`

Download (or copy from the npm VM image package) and check the VM image for this Bocker.

```text
Download (or copy from the npm VM image package) and check the VM image for this Bocker

Usage: bocker machine fetch [OPTIONS]

Options:
      --force  Read every VM image file from the selected source again, bypassing the cache
  -h, --help   Print help
```

### `bocker machine start`

Start the Bocker VM, creating it on first use.

```text
Start the Bocker VM, creating it on first use

Usage: bocker machine start [OPTIONS]

Options:
      --cpus <CPUS>            Virtual CPUs (default: half of this machine's)
      --memory <MEMORY>        Memory in MiB (default 4096)
      --disk-size <DISK_SIZE>  Data disk size in GiB, when the disk is created (default 64)
  -h, --help                   Print help
```

### `bocker machine stop`

Stop the Bocker VM.

```text
Stop the Bocker VM

Usage: bocker machine stop

Options:
  -h, --help  Print help
```

### `bocker machine status`

Show the Bocker VM's state and settings.

```text
Show the Bocker VM's state and settings

Usage: bocker machine status

Options:
  -h, --help  Print help
```

### `bocker machine rm`

Remove the Bocker VM and its data disk (the downloaded image stays).

```text
Remove the Bocker VM and its data disk (the downloaded image stays)

Usage: bocker machine rm [OPTIONS]

Options:
  -f, --force  Stop it first if it is running
  -h, --help   Print help
```

## `bocker ui`

Open the browser interface for this computer's containers.

```text
Open the browser interface for this computer's containers

Usage: bocker ui [OPTIONS]

Options:
      --port <PORT>        Port on 127.0.0.1 (0 picks a free one) [env: BOCKER_UI_PORT=] [default: 7070]
      --no-open            Print the address instead of opening the browser
      --json               Print one line of JSON for a program instead, and don't open the browser
      --exit-with-stdin    Stop when standard input closes, as it does when the program that started this ends
      --forward <ADDRESS>  Show the containers of the Engine API at unix:///PATH instead
  -h, --help               Print help
```

## `bocker load`

Load a Docker archive or OCI image layout from a file or stdin.

```text
Load a Docker archive or OCI image layout from a file or stdin

Usage: bocker load [OPTIONS]

Options:
  -i, --input <INPUT>        
      --platform <PLATFORM>  Select an image platform as OS/ARCH[/VARIANT]
  -h, --help                 Print help
```

## `bocker save`

Export local images as a Docker or OCI archive.

```text
Export local images as a Docker or OCI archive

Usage: bocker save [OPTIONS] <IMAGES>...

Arguments:
  <IMAGES>...  

Options:
  -o, --output <OUTPUT>  Write the archive to a file instead of stdout
      --format <FORMAT>  Choose the output archive format [default: docker] [possible values: docker, oci]
  -h, --help             Print help
```

## `bocker import`

Create an image from a root filesystem archive.

```text
Create an image from a root filesystem archive

Usage: bocker import [OPTIONS] <ARCHIVE> [REFERENCE]

Arguments:
  <ARCHIVE>    Root filesystem tar archive, HTTP(S) URL, or - for stdin
  [REFERENCE]  Tag the resulting image as REPOSITORY[:TAG]

Options:
  -m, --message <MESSAGE>     Record a comment in the image history
  -c, --change <INSTRUCTION>  Apply a Dockerfile configuration instruction
      --platform <PLATFORM>   Set image platform as OS/ARCH[/VARIANT]
  -h, --help                  Print help
```

## `bocker history`

Show the recorded history of an image.

```text
Show the recorded history of an image

Usage: bocker history [OPTIONS] <IMAGE>

Arguments:
  <IMAGE>  

Options:
  -q, --quiet                Print only image IDs
      --no-trunc             Show complete image IDs and commands
  -H, --human[=<HUMAN>]      Display sizes and dates in human-readable form [default: true] [possible values: true, false]
      --format <FORMAT>      Output as a table, newline-delimited JSON, or a Go template [default: table]
      --platform <PLATFORM>  Select the stored image platform as OS/ARCH[/VARIANT]
  -h, --help                 Print help
```

## `bocker images`

List imported images.

```text
List imported images

Usage: bocker images [OPTIONS] [REPOSITORY]

Arguments:
  [REPOSITORY]  List images with this repository and optional tag

Options:
  -f, --filter <FILTER>  Filter by reference, dangling, label, before, since, or until
      --format <FORMAT>  Output a table, newline-delimited JSON, or a Go template
  -q, --quiet            Only show unique image IDs
      --no-trunc         Show full image IDs
      --digests          Include the repository digest column
  -h, --help             Print help
```

## `bocker network`

Manage networks.

Subcommands: [`create`](#bocker-network-create) · [`ls`](#bocker-network-ls) · [`inspect`](#bocker-network-inspect) · [`rm`](#bocker-network-rm) · [`prune`](#bocker-network-prune) · [`connect`](#bocker-network-connect) · [`disconnect`](#bocker-network-disconnect)

```text
Manage networks

Usage: bocker network <COMMAND>

Commands:
  create      Create a network
  ls          List networks
  inspect     Show network details as JSON
  rm          Remove networks
  prune       Remove unused user-defined networks
  connect     Connect a container to a network
  disconnect  Disconnect a container from a network
  help        Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

### `bocker network create`

Create a network.

```text
Create a network

Usage: bocker network create [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
  -d, --driver <DRIVER>      Network driver (only bridge is supported) [default: bridge]
  -o, --opt <KEY=VALUE>      Driver-specific option (not supported)
      --label <KEY[=VALUE]>  Set a network label
      --subnet <SUBNET>      IPv4 subnet in CIDR form
      --gateway <GATEWAY>    IPv4 gateway inside the subnet
      --internal             Restrict external access to the network
      --attachable           Allow manual container attachment (recorded for compatibility)
  -h, --help                 Print help
```

### `bocker network ls`

List networks.

```text
List networks

Usage: bocker network ls [OPTIONS]

Options:
  -q, --quiet            Only print network IDs
  -f, --filter <FILTER>  Filter by name=, id=, label=, driver=, type=custom|builtin or dangling=
      --format <FORMAT>  table, json, or a Go template [default: table]
      --no-trunc         Show full network IDs
  -h, --help             Print help
```

### `bocker network inspect`

Show network details as JSON.

```text
Show network details as JSON

Usage: bocker network inspect <NETWORK>...

Arguments:
  <NETWORK>...  

Options:
  -h, --help  Print help
```

### `bocker network rm`

Remove networks.

```text
Remove networks

Usage: bocker network rm [OPTIONS] <NETWORK>...

Arguments:
  <NETWORK>...  

Options:
  -f, --force  Ignore networks that do not exist
  -h, --help   Print help
```

### `bocker network prune`

Remove unused user-defined networks.

```text
Remove unused user-defined networks

Usage: bocker network prune [OPTIONS]

Options:
  -f, --force            Skip the confirmation prompt
      --filter <FILTER>  Limit pruning by age or label (until=, label=, label!=)
  -h, --help             Print help
```

### `bocker network connect`

Connect a container to a network.

```text
Connect a container to a network

Usage: bocker network connect [OPTIONS] <NETWORK> <CONTAINER>

Arguments:
  <NETWORK>    
  <CONTAINER>  

Options:
      --alias <ALIASES>  Add a network-scoped alias for the container
      --ip <IP>          IPv4 address on a network with a user-configured subnet
  -h, --help             Print help
```

### `bocker network disconnect`

Disconnect a container from a network.

```text
Disconnect a container from a network

Usage: bocker network disconnect [OPTIONS] <NETWORK> <CONTAINER>

Arguments:
  <NETWORK>    
  <CONTAINER>  

Options:
  -f, --force  Ignore a container that is not connected
  -h, --help   Print help
```

## `bocker volume`

Manage volumes.

Subcommands: [`create`](#bocker-volume-create) · [`ls`](#bocker-volume-ls) · [`inspect`](#bocker-volume-inspect) · [`rm`](#bocker-volume-rm) · [`prune`](#bocker-volume-prune)

```text
Manage volumes

Usage: bocker volume <COMMAND>

Commands:
  create   Create a volume
  ls       List volumes
  inspect  Show volume details as JSON
  rm       Remove volumes
  prune    Remove unused volumes
  help     Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

### `bocker volume create`

Create a volume.

```text
Create a volume

Usage: bocker volume create [OPTIONS] [NAME]

Arguments:
  [NAME]  

Options:
  -d, --driver <DRIVER>      Volume driver (only local is supported) [default: local]
  -o, --opt <KEY=VALUE>      Driver option: type=none, o=bind and device=/PATH make a host-folder volume
      --label <KEY[=VALUE]>  Set a volume label
  -h, --help                 Print help
```

### `bocker volume ls`

List volumes.

```text
List volumes

Usage: bocker volume ls [OPTIONS]

Options:
  -q, --quiet            Only print volume names
  -f, --filter <FILTER>  Filter by dangling=, name=, label= or driver=
      --format <FORMAT>  table, json, or a Go template [default: table]
  -h, --help             Print help
```

### `bocker volume inspect`

Show volume details as JSON.

```text
Show volume details as JSON

Usage: bocker volume inspect <VOLUME>...

Arguments:
  <VOLUME>...  

Options:
  -h, --help  Print help
```

### `bocker volume rm`

Remove volumes.

```text
Remove volumes

Usage: bocker volume rm [OPTIONS] <VOLUME>...

Arguments:
  <VOLUME>...  

Options:
  -f, --force  Ignore volumes that do not exist
  -h, --help   Print help
```

### `bocker volume prune`

Remove unused volumes.

```text
Remove unused volumes

Usage: bocker volume prune [OPTIONS]

Options:
  -a, --all              Remove named volumes as well as anonymous ones
  -f, --force            Skip the confirmation prompt
      --filter <FILTER>  Limit pruning by label (label=, label!=)
  -h, --help             Print help
```

## `bocker image`

Manage images.

Subcommands: [`ls`](#bocker-image-ls) · [`pull`](#bocker-image-pull) · [`push`](#bocker-image-push) · [`save`](#bocker-image-save) · [`import`](#bocker-image-import) · [`history`](#bocker-image-history) · [`tag`](#bocker-image-tag) · [`inspect`](#bocker-image-inspect) · [`rm`](#bocker-image-rm) · [`prune`](#bocker-image-prune)

```text
Manage images

Usage: bocker image <COMMAND>

Commands:
  ls       
  pull     Pull a compatible image from an OCI registry
  push     Push a tagged local image to an OCI registry
  save     Export local images as a Docker or OCI archive
  import   Create an image from a root filesystem archive
  history  Show the recorded history of an image
  tag      Create a local tag that refers to an existing image
  inspect  Show details of one or more images
  rm       Remove one or more local images or tags
  prune    Remove unused local images
  help     Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

### `bocker image ls`

```text
Usage: bocker image ls [OPTIONS] [REPOSITORY]

Arguments:
  [REPOSITORY]  List images with this repository and optional tag

Options:
  -f, --filter <FILTER>  Filter by reference, dangling, label, before, since, or until
      --format <FORMAT>  Output a table, newline-delimited JSON, or a Go template
  -q, --quiet            Only show unique image IDs
      --no-trunc         Show full image IDs
      --digests          Include the repository digest column
  -h, --help             Print help
```

### `bocker image pull`

Pull a compatible image from an OCI registry.

```text
Pull a compatible image from an OCI registry

Usage: bocker image pull [OPTIONS] <IMAGE>

Arguments:
  <IMAGE>  

Options:
      --insecure-registry    
      --platform <PLATFORM>  Select OS/ARCH[/VARIANT] from a multi-platform image
  -h, --help                 Print help
```

### `bocker image push`

Push a tagged local image to an OCI registry.

```text
Push a tagged local image to an OCI registry

Usage: bocker image push [OPTIONS] <IMAGE>

Arguments:
  <IMAGE>  

Options:
      --insecure-registry  
  -h, --help               Print help
```

### `bocker image save`

Export local images as a Docker or OCI archive.

```text
Export local images as a Docker or OCI archive

Usage: bocker image save [OPTIONS] <IMAGES>...

Arguments:
  <IMAGES>...  

Options:
  -o, --output <OUTPUT>  Write the archive to a file instead of stdout
      --format <FORMAT>  Choose the output archive format [default: docker] [possible values: docker, oci]
  -h, --help             Print help
```

### `bocker image import`

Create an image from a root filesystem archive.

```text
Create an image from a root filesystem archive

Usage: bocker image import [OPTIONS] <ARCHIVE> [REFERENCE]

Arguments:
  <ARCHIVE>    Root filesystem tar archive, HTTP(S) URL, or - for stdin
  [REFERENCE]  Tag the resulting image as REPOSITORY[:TAG]

Options:
  -m, --message <MESSAGE>     Record a comment in the image history
  -c, --change <INSTRUCTION>  Apply a Dockerfile configuration instruction
      --platform <PLATFORM>   Set image platform as OS/ARCH[/VARIANT]
  -h, --help                  Print help
```

### `bocker image history`

Show the recorded history of an image.

```text
Show the recorded history of an image

Usage: bocker image history [OPTIONS] <IMAGE>

Arguments:
  <IMAGE>  

Options:
  -q, --quiet                Print only image IDs
      --no-trunc             Show complete image IDs and commands
  -H, --human[=<HUMAN>]      Display sizes and dates in human-readable form [default: true] [possible values: true, false]
      --format <FORMAT>      Output as a table, newline-delimited JSON, or a Go template [default: table]
      --platform <PLATFORM>  Select the stored image platform as OS/ARCH[/VARIANT]
  -h, --help                 Print help
```

### `bocker image tag`

Create a local tag that refers to an existing image.

```text
Create a local tag that refers to an existing image

Usage: bocker image tag <SOURCE> <TARGET>

Arguments:
  <SOURCE>  
  <TARGET>  

Options:
  -h, --help  Print help
```

### `bocker image inspect`

Show details of one or more images.

```text
Show details of one or more images

Usage: bocker image inspect [OPTIONS] <IMAGE>...

Arguments:
  <IMAGE>...  

Options:
  -f, --format <FORMAT>  Output a Go template's text for each image, or compact JSON (json)
  -h, --help             Print help
```

### `bocker image rm`

Remove one or more local images or tags.

```text
Remove one or more local images or tags

Usage: bocker image rm [OPTIONS] <IMAGE>...

Arguments:
  <IMAGE>...  

Options:
  -f, --force  Remove an image that has several tags or that stopped containers use
  -h, --help   Print help
```

### `bocker image prune`

Remove unused local images.

```text
Remove unused local images

Usage: bocker image prune [OPTIONS]

Options:
  -a, --all              Remove all unused images, including tagged images
  -f, --force            Skip the confirmation prompt
      --filter <FILTER>  Limit pruning by age or label (until=, label=, label!=)
  -h, --help             Print help
```

## `bocker tag`

Create a local tag that refers to an existing image.

```text
Create a local tag that refers to an existing image

Usage: bocker tag <SOURCE> <TARGET>

Arguments:
  <SOURCE>  
  <TARGET>  

Options:
  -h, --help  Print help
```

## `bocker rmi`

Remove one or more local images or tags.

```text
Remove one or more local images or tags

Usage: bocker rmi [OPTIONS] <IMAGE>...

Arguments:
  <IMAGE>...  

Options:
  -f, --force  Remove an image that has several tags or that stopped containers use
  -h, --help   Print help
```

## `bocker create`

Create a container without starting it.

```text
Create a container without starting it

Usage: bocker create [OPTIONS] <IMAGE> [COMMAND]...

Arguments:
  <IMAGE>       Image to run: a name, or the ID of a local image
  [COMMAND]...  Command and arguments to run instead of the image's own command

Options:
      --read-only
          Mount the container's root filesystem read-only
      --name <NAME>
          Name the container
  -t, --tty
          Give the container a terminal
  -i, --interactive
          Keep stdin open for later attach clients
  -e, --env <KEY[=VALUE]>
          Set an environment variable, or pass on the caller's with only KEY
      --env-file <FILE>
          Read environment variables from a file, before explicit -e overrides
      --stop-signal <STOP_SIGNAL>
          Override the image stop signal
      --stop-timeout <STOP_TIMEOUT>
          Seconds before SIGKILL, or -1 to wait indefinitely
  -l, --label <KEY[=VALUE]>
          Set a container label
      --label-file <FILE>
          Read label assignments before explicit label overrides
  -w, --workdir <WORKDIR>
          Working directory inside the container
      --entrypoint <ENTRYPOINT>
          Replace the image's entrypoint
      --network <NETWORK>
          Network mode: none, host, or a user-defined network [default: none]
      --network-alias <NETWORK_ALIASES>
          Add a network-scoped alias on a user-defined network
      --ip <IP>
          IPv4 address on a user-defined network with a configured subnet
      --dns <IP>
          Set a DNS server
      --dns-search <DOMAIN>
          Set a DNS search domain (`.` for none)
      --dns-option <OPTION>
          Set a DNS resolver option
      --add-host <HOST:IP>
          Add a host-to-IP mapping to /etc/hosts (IP may be host-gateway)
  -p, --publish <[IP:][HOST[-END]:]CONTAINER[-END][/PROTO]>
          Publish a container port or range (`/tcp` or `/udp`) on the host
  -P, --publish-all
          Publish every exposed port on a free loopback port
      --expose <PORT[-END][/PROTO]>
          Expose a port or range for --publish-all, in addition to the image's
  -v, --volume <[SOURCE:]TARGET[:OPTIONS]>
          Bind a host path or mount a named or anonymous volume
      --mount <SPEC>
          Attach a bind, volume or tmpfs mount (type=,source=,target=,readonly,...)
      --tmpfs <PATH[:OPTIONS]>
          Mount a tmpfs at PATH, with optional mount options
      --pull <PULL>
          Pull the image before starting or creating the container [default: missing] [possible values: always, missing, never]
      --insecure-registry
          Allow plain HTTP when pulling from a loopback registry
      --platform <PLATFORM>
          Use this image platform (`OS/ARCH[/VARIANT]`), pulling it if needed
      --restart <POLICY>
          Restart policy: no, on-failure[:MAX], always or unless-stopped
      --health-cmd <COMMAND>
          Command to run inside the container to check its health
      --health-interval <DURATION>
          Time between health checks (for example 30s or 1m30s)
      --health-timeout <DURATION>
          Longest time one health check may run
      --health-retries <COUNT>
          Consecutive failures needed to report the container unhealthy
      --health-start-period <DURATION>
          Startup time during which failed checks do not count
      --no-healthcheck
          Disable any health check the image defines
  -m, --memory <BYTES>
          Memory limit (for example 512m or 2g)
      --memory-reservation <BYTES>
          Soft memory limit
      --memory-swap <BYTES>
          Memory plus swap limit, or -1 for unlimited swap
      --cpus <NUMBER>
          Number of CPUs (for example 1.5)
  -c, --cpu-shares <SHARES>
          Relative CPU weight
      --cpu-period <MICROSECONDS>
          CPU CFS period in microseconds
      --cpu-quota <MICROSECONDS>
          CPU CFS quota in microseconds
      --cpuset-cpus <LIST>
          CPUs the container may use (for example 0-2 or 0,3)
      --cpuset-mems <LIST>
          Memory nodes the container may use
      --pids-limit <COUNT>
          Process limit, or -1 for unlimited
      --ulimit <TYPE=SOFT[:HARD]>
          Set a resource limit as TYPE=SOFT[:HARD]
      --shm-size <BYTES>
          Size of /dev/shm
      --cap-add <CAPABILITY>
          Add a Linux capability, or ALL
      --cap-drop <CAPABILITY>
          Drop a Linux capability, or ALL
      --privileged
          Grant every capability and lift the seccomp filter and path masks, within the rootless user namespace
      --security-opt <OPTION>
          no-new-privileges[=true|false] or seccomp=unconfined
  -u, --user <USER[:GROUP]>
          Run as USER[:GROUP], by name or numeric ID
      --group-add <GROUP>
          Add a supplementary group, by name or numeric ID
      --init[=<BOOL>]
          Run an init in the container that forwards signals and reaps processes [default: false] [possible values: true, false]
  -h, --help
          Print help
```

## `bocker update`

Change container resource limits and restart policies.

```text
Change container resource limits and restart policies

Usage: bocker update [OPTIONS] <CONTAINER>...

Arguments:
  <CONTAINER>...  

Options:
  -m, --memory <BYTES>              Memory limit (for example 512m or 2g)
      --memory-reservation <BYTES>  Soft memory limit
      --memory-swap <BYTES>         Memory plus swap limit, or -1 for unlimited swap
      --cpus <NUMBER>               Number of CPUs (for example 1.5)
  -c, --cpu-shares <SHARES>         Relative CPU weight
      --cpu-period <MICROSECONDS>   CPU CFS period in microseconds
      --cpu-quota <MICROSECONDS>    CPU CFS quota in microseconds
      --cpuset-cpus <LIST>          CPUs the container may use (for example 0-2 or 0,3)
      --cpuset-mems <LIST>          Memory nodes the container may use
      --pids-limit <COUNT>          Process limit, or -1 for unlimited
      --restart <POLICY>            Restart policy: no, on-failure[:MAX], always or unless-stopped
  -h, --help                        Print help
```

## `bocker cp`

Copy files between a container and the local filesystem.

```text
Copy files between a container and the local filesystem

Usage: bocker cp [OPTIONS] <SOURCE> <DESTINATION>

Arguments:
  <SOURCE>       
  <DESTINATION>  

Options:
  -a, --archive      Preserve source UID and GID where the rootless mapping permits it
  -L, --follow-link  Follow a symlink at the source path
  -q, --quiet        Suppress progress output
  -h, --help         Print help
```

## `bocker top`

List a container's processes.

```text
List a container's processes

Usage: bocker top <CONTAINER> [OPTIONS]...

Arguments:
  <CONTAINER>   
  [OPTIONS]...  Process options, such as -eo pid,ppid,comm

Options:
  -h, --help  Print help
```

## `bocker stats`

Display container resource usage.

```text
Display container resource usage

Usage: bocker stats [OPTIONS] [CONTAINER]...

Arguments:
  [CONTAINER]...  

Options:
  -a, --all              Include inactive containers
      --no-stream        Print one sample and exit
      --no-trunc         Print full container IDs
      --format <FORMAT>  Table, json or a Go template [default: table]
  -h, --help             Print help
```

## `bocker attach`

Connect to a detached container.

```text
Connect to a detached container

Usage: bocker attach [OPTIONS] <CONTAINER>

Arguments:
  <CONTAINER>  

Options:
      --detach-keys <DETACH_KEYS>  Comma-separated keys for disconnecting from a terminal [default: ctrl-p,ctrl-q]
      --no-stdin                   Only connect to the output stream
      --sig-proxy <SIG_PROXY>      Forward common signals to the workload [default: true] [possible values: true, false]
  -h, --help                       Print help
```

## `bocker rename`

Change a container name without restarting it.

```text
Change a container name without restarting it

Usage: bocker rename <CONTAINER> <NEW_NAME>

Arguments:
  <CONTAINER>  
  <NEW_NAME>   

Options:
  -h, --help  Print help
```

## `bocker pause`

Freeze all processes in one or more running containers.

```text
Freeze all processes in one or more running containers

Usage: bocker pause <CONTAINER>...

Arguments:
  <CONTAINER>...  

Options:
  -h, --help  Print help
```

## `bocker unpause`

Resume processes in one or more paused containers.

```text
Resume processes in one or more paused containers

Usage: bocker unpause <CONTAINER>...

Arguments:
  <CONTAINER>...  

Options:
  -h, --help  Print help
```

## `bocker commit`

Create an image from a container's changes.

```text
Create an image from a container's changes

Usage: bocker commit [OPTIONS] <CONTAINER> [REPOSITORY]

Arguments:
  <CONTAINER>   
  [REPOSITORY]  

Options:
  -a, --author <AUTHOR>    [default: ""]
  -m, --message <MESSAGE>  [default: ""]
  -c, --change <CHANGES>   
  -p, --pause[=<PAUSE>]    Pause a running container while capturing the new layer [default: true] [possible values: true, false]
  -h, --help               Print help
```

## `bocker diff`

Inspect changes to a container's filesystem.

```text
Inspect changes to a container's filesystem

Usage: bocker diff <CONTAINER>

Arguments:
  <CONTAINER>  

Options:
  -h, --help  Print help
```

## `bocker export`

Export a container's filesystem as a tar archive.

```text
Export a container's filesystem as a tar archive

Usage: bocker export [OPTIONS] <CONTAINER>

Arguments:
  <CONTAINER>  

Options:
  -o, --output <OUTPUT>  Write to a file instead of stdout
  -h, --help             Print help
```

## `bocker container`

Manage containers.

Subcommands: [`update`](#bocker-container-update) · [`kill`](#bocker-container-kill) · [`wait`](#bocker-container-wait) · [`ls`](#bocker-container-ls) · [`inspect`](#bocker-container-inspect) · [`start`](#bocker-container-start) · [`stop`](#bocker-container-stop) · [`restart`](#bocker-container-restart) · [`rm`](#bocker-container-rm) · [`prune`](#bocker-container-prune) · [`cp`](#bocker-container-cp) · [`top`](#bocker-container-top) · [`stats`](#bocker-container-stats) · [`attach`](#bocker-container-attach) · [`rename`](#bocker-container-rename) · [`pause`](#bocker-container-pause) · [`unpause`](#bocker-container-unpause) · [`commit`](#bocker-container-commit) · [`diff`](#bocker-container-diff) · [`export`](#bocker-container-export)

```text
Manage containers

Usage: bocker container <COMMAND>

Commands:
  update   Change container resource limits and restart policies
  kill     Send a signal to one or more running containers
  wait     Wait for containers and print their exit codes
  ls       List containers [aliases: list, ps]
  inspect  Show the configuration and state of one or more containers
  start    Start existing containers
  stop     Send a stop signal and wait before forcing shutdown
  restart  Stop and start one or more containers
  rm       Remove containers
  prune    Remove stopped containers
  cp       Copy files between a container and the local filesystem
  top      List a container's processes
  stats    Display container resource usage
  attach   Connect to a detached container
  rename   Change a container name without restarting it
  pause    Freeze all processes in one or more running containers
  unpause  Resume processes in one or more paused containers
  commit   Create an image from a container's changes
  diff     Inspect changes to a container's filesystem
  export   Export a container's filesystem as a tar archive
  help     Print this message or the help of the given subcommand(s)

Options:
  -h, --help  Print help
```

### `bocker container update`

Change container resource limits and restart policies.

```text
Change container resource limits and restart policies

Usage: bocker container update [OPTIONS] <CONTAINER>...

Arguments:
  <CONTAINER>...  

Options:
  -m, --memory <BYTES>              Memory limit (for example 512m or 2g)
      --memory-reservation <BYTES>  Soft memory limit
      --memory-swap <BYTES>         Memory plus swap limit, or -1 for unlimited swap
      --cpus <NUMBER>               Number of CPUs (for example 1.5)
  -c, --cpu-shares <SHARES>         Relative CPU weight
      --cpu-period <MICROSECONDS>   CPU CFS period in microseconds
      --cpu-quota <MICROSECONDS>    CPU CFS quota in microseconds
      --cpuset-cpus <LIST>          CPUs the container may use (for example 0-2 or 0,3)
      --cpuset-mems <LIST>          Memory nodes the container may use
      --pids-limit <COUNT>          Process limit, or -1 for unlimited
      --restart <POLICY>            Restart policy: no, on-failure[:MAX], always or unless-stopped
  -h, --help                        Print help
```

### `bocker container kill`

Send a signal to one or more running containers.

```text
Send a signal to one or more running containers

Usage: bocker container kill [OPTIONS] <CONTAINER>...

Arguments:
  <CONTAINER>...  

Options:
  -s, --signal <SIGNAL>  Signal to send [default: KILL]
  -h, --help             Print help
```

### `bocker container wait`

Wait for containers and print their exit codes.

```text
Wait for containers and print their exit codes

Usage: bocker container wait <CONTAINER>...

Arguments:
  <CONTAINER>...  

Options:
  -h, --help  Print help
```

### `bocker container ls`

List containers.

```text
List containers

Usage: bocker container ls [OPTIONS]

Options:
  -a, --all                 Show all containers, not only running and paused ones
  -f, --filter <KEY=VALUE>  Filter by name, label, status, ancestor and more (KEY=VALUE)
      --format <FORMAT>     Output a table, newline-delimited JSON, or a Go template
  -n, --last <N>            Show the N last created containers in any state [default: -1]
  -l, --latest              Show the last created container in any state
  -q, --quiet               Only print container IDs
      --no-trunc            Show full IDs and commands
  -s, --size                Show the size of each container's changes and image
  -h, --help                Print help
```

### `bocker container inspect`

Show the configuration and state of one or more containers.

```text
Show the configuration and state of one or more containers

Usage: bocker container inspect [OPTIONS] <CONTAINER>...

Arguments:
  <CONTAINER>...  

Options:
  -f, --format <FORMAT>  Output a Go template's text for each container, or compact JSON (json)
  -s, --size             Show the sizes of the container's files (SizeRw and SizeRootFs)
  -h, --help             Print help
```

### `bocker container start`

Start existing containers.

```text
Start existing containers

Usage: bocker container start [OPTIONS] <CONTAINER>...

Arguments:
  <CONTAINER>...  

Options:
  -a, --attach                     
  -i, --interactive                
      --detach-keys <DETACH_KEYS>  Comma-separated keys for disconnecting from a terminal [default: ctrl-p,ctrl-q]
  -h, --help                       Print help
```

### `bocker container stop`

Send a stop signal and wait before forcing shutdown.

```text
Send a stop signal and wait before forcing shutdown

Usage: bocker container stop [OPTIONS] <CONTAINER>...

Arguments:
  <CONTAINER>...  

Options:
  -t, --timeout <TIMEOUT>  Seconds before SIGKILL. Use -1 for an indefinite wait [alias: --time]
  -s, --signal <SIGNAL>    
  -h, --help               Print help
```

### `bocker container restart`

Stop and start one or more containers.

```text
Stop and start one or more containers

Usage: bocker container restart [OPTIONS] <CONTAINER>...

Arguments:
  <CONTAINER>...  

Options:
  -t, --timeout <TIMEOUT>  Seconds before SIGKILL. Use -1 for an indefinite wait [alias: --time]
  -s, --signal <SIGNAL>    
  -h, --help               Print help
```

### `bocker container rm`

Remove containers.

```text
Remove containers

Usage: bocker container rm [OPTIONS] <CONTAINER>...

Arguments:
  <CONTAINER>...  

Options:
  -f, --force    Kill running containers before removal
  -v, --volumes  Remove anonymous volumes associated with the container
  -h, --help     Print help
```

### `bocker container prune`

Remove stopped containers.

```text
Remove stopped containers

Usage: bocker container prune [OPTIONS]

Options:
  -f, --force            Skip confirmation
      --filter <FILTER>  Limit by creation time or labels (until=, label=, label!=)
  -h, --help             Print help
```

### `bocker container cp`

Copy files between a container and the local filesystem.

```text
Copy files between a container and the local filesystem

Usage: bocker container cp [OPTIONS] <SOURCE> <DESTINATION>

Arguments:
  <SOURCE>       
  <DESTINATION>  

Options:
  -a, --archive      Preserve source UID and GID where the rootless mapping permits it
  -L, --follow-link  Follow a symlink at the source path
  -q, --quiet        Suppress progress output
  -h, --help         Print help
```

### `bocker container top`

List a container's processes.

```text
List a container's processes

Usage: bocker container top <CONTAINER> [OPTIONS]...

Arguments:
  <CONTAINER>   
  [OPTIONS]...  Process options, such as -eo pid,ppid,comm

Options:
  -h, --help  Print help
```

### `bocker container stats`

Display container resource usage.

```text
Display container resource usage

Usage: bocker container stats [OPTIONS] [CONTAINER]...

Arguments:
  [CONTAINER]...  

Options:
  -a, --all              Include inactive containers
      --no-stream        Print one sample and exit
      --no-trunc         Print full container IDs
      --format <FORMAT>  Table, json or a Go template [default: table]
  -h, --help             Print help
```

### `bocker container attach`

Connect to a detached container.

```text
Connect to a detached container

Usage: bocker container attach [OPTIONS] <CONTAINER>

Arguments:
  <CONTAINER>  

Options:
      --detach-keys <DETACH_KEYS>  Comma-separated keys for disconnecting from a terminal [default: ctrl-p,ctrl-q]
      --no-stdin                   Only connect to the output stream
      --sig-proxy <SIG_PROXY>      Forward common signals to the workload [default: true] [possible values: true, false]
  -h, --help                       Print help
```

### `bocker container rename`

Change a container name without restarting it.

```text
Change a container name without restarting it

Usage: bocker container rename <CONTAINER> <NEW_NAME>

Arguments:
  <CONTAINER>  
  <NEW_NAME>   

Options:
  -h, --help  Print help
```

### `bocker container pause`

Freeze all processes in one or more running containers.

```text
Freeze all processes in one or more running containers

Usage: bocker container pause <CONTAINER>...

Arguments:
  <CONTAINER>...  

Options:
  -h, --help  Print help
```

### `bocker container unpause`

Resume processes in one or more paused containers.

```text
Resume processes in one or more paused containers

Usage: bocker container unpause <CONTAINER>...

Arguments:
  <CONTAINER>...  

Options:
  -h, --help  Print help
```

### `bocker container commit`

Create an image from a container's changes.

```text
Create an image from a container's changes

Usage: bocker container commit [OPTIONS] <CONTAINER> [REPOSITORY]

Arguments:
  <CONTAINER>   
  [REPOSITORY]  

Options:
  -a, --author <AUTHOR>    [default: ""]
  -m, --message <MESSAGE>  [default: ""]
  -c, --change <CHANGES>   
  -p, --pause[=<PAUSE>]    Pause a running container while capturing the new layer [default: true] [possible values: true, false]
  -h, --help               Print help
```

### `bocker container diff`

Inspect changes to a container's filesystem.

```text
Inspect changes to a container's filesystem

Usage: bocker container diff <CONTAINER>

Arguments:
  <CONTAINER>  

Options:
  -h, --help  Print help
```

### `bocker container export`

Export a container's filesystem as a tar archive.

```text
Export a container's filesystem as a tar archive

Usage: bocker container export [OPTIONS] <CONTAINER>

Arguments:
  <CONTAINER>  

Options:
  -o, --output <OUTPUT>  Write to a file instead of stdout
  -h, --help             Print help
```

## `bocker run`

Create and start a container.

```text
Create and start a container

Usage: bocker run [OPTIONS] <IMAGE> [COMMAND]...

Arguments:
  <IMAGE>       Image to run: a name, or the ID of a local image
  [COMMAND]...  Command and arguments to run instead of the image's own command

Options:
      --rm
          Remove the container when it exits
  -d, --detach
          Run in the background and print the container's name
      --read-only
          Mount the container's root filesystem read-only
      --detach-keys <DETACH_KEYS>
          Comma-separated keys for disconnecting from a terminal [default: ctrl-p,ctrl-q]
      --sig-proxy <SIG_PROXY>
          Forward received signals to the workload [default: true] [possible values: true, false]
      --name <NAME>
          Name the container
  -t, --tty
          Give the container a terminal
  -i, --interactive
          Keep stdin open for later attach clients
  -e, --env <KEY[=VALUE]>
          Set an environment variable, or pass on the caller's with only KEY
      --env-file <FILE>
          Read environment variables from a file, before explicit -e overrides
      --stop-signal <STOP_SIGNAL>
          Override the image stop signal
      --stop-timeout <STOP_TIMEOUT>
          Seconds before SIGKILL, or -1 to wait indefinitely
  -l, --label <KEY[=VALUE]>
          Set a container label
      --label-file <FILE>
          Read label assignments before explicit label overrides
  -w, --workdir <WORKDIR>
          Working directory inside the container
      --entrypoint <ENTRYPOINT>
          Replace the image's entrypoint
      --network <NETWORK>
          Network mode: none, host, or a user-defined network [default: none]
      --network-alias <NETWORK_ALIASES>
          Add a network-scoped alias on a user-defined network
      --ip <IP>
          IPv4 address on a user-defined network with a configured subnet
      --dns <IP>
          Set a DNS server
      --dns-search <DOMAIN>
          Set a DNS search domain (`.` for none)
      --dns-option <OPTION>
          Set a DNS resolver option
      --add-host <HOST:IP>
          Add a host-to-IP mapping to /etc/hosts (IP may be host-gateway)
  -p, --publish <[IP:][HOST[-END]:]CONTAINER[-END][/PROTO]>
          Publish a container port or range (`/tcp` or `/udp`) on the host
  -P, --publish-all
          Publish every exposed port on a free loopback port
      --expose <PORT[-END][/PROTO]>
          Expose a port or range for --publish-all, in addition to the image's
  -v, --volume <[SOURCE:]TARGET[:OPTIONS]>
          Bind a host path or mount a named or anonymous volume
      --mount <SPEC>
          Attach a bind, volume or tmpfs mount (type=,source=,target=,readonly,...)
      --tmpfs <PATH[:OPTIONS]>
          Mount a tmpfs at PATH, with optional mount options
      --pull <PULL>
          Pull the image before starting or creating the container [default: missing] [possible values: always, missing, never]
      --insecure-registry
          Allow plain HTTP when pulling from a loopback registry
      --platform <PLATFORM>
          Use this image platform (`OS/ARCH[/VARIANT]`), pulling it if needed
      --restart <POLICY>
          Restart policy: no, on-failure[:MAX], always or unless-stopped
      --health-cmd <COMMAND>
          Command to run inside the container to check its health
      --health-interval <DURATION>
          Time between health checks (for example 30s or 1m30s)
      --health-timeout <DURATION>
          Longest time one health check may run
      --health-retries <COUNT>
          Consecutive failures needed to report the container unhealthy
      --health-start-period <DURATION>
          Startup time during which failed checks do not count
      --no-healthcheck
          Disable any health check the image defines
  -m, --memory <BYTES>
          Memory limit (for example 512m or 2g)
      --memory-reservation <BYTES>
          Soft memory limit
      --memory-swap <BYTES>
          Memory plus swap limit, or -1 for unlimited swap
      --cpus <NUMBER>
          Number of CPUs (for example 1.5)
  -c, --cpu-shares <SHARES>
          Relative CPU weight
      --cpu-period <MICROSECONDS>
          CPU CFS period in microseconds
      --cpu-quota <MICROSECONDS>
          CPU CFS quota in microseconds
      --cpuset-cpus <LIST>
          CPUs the container may use (for example 0-2 or 0,3)
      --cpuset-mems <LIST>
          Memory nodes the container may use
      --pids-limit <COUNT>
          Process limit, or -1 for unlimited
      --ulimit <TYPE=SOFT[:HARD]>
          Set a resource limit as TYPE=SOFT[:HARD]
      --shm-size <BYTES>
          Size of /dev/shm
      --cap-add <CAPABILITY>
          Add a Linux capability, or ALL
      --cap-drop <CAPABILITY>
          Drop a Linux capability, or ALL
      --privileged
          Grant every capability and lift the seccomp filter and path masks, within the rootless user namespace
      --security-opt <OPTION>
          no-new-privileges[=true|false] or seccomp=unconfined
  -u, --user <USER[:GROUP]>
          Run as USER[:GROUP], by name or numeric ID
      --group-add <GROUP>
          Add a supplementary group, by name or numeric ID
      --init[=<BOOL>]
          Run an init in the container that forwards signals and reaps processes [default: false] [possible values: true, false]
  -h, --help
          Print help
```

## `bocker workspace`

Run with the current directory mounted at /workspace.

```text
Run with the current directory mounted at /workspace

Usage: bocker workspace [OPTIONS] <IMAGE> [COMMAND]...

Arguments:
  <IMAGE>       Image to run: a name, or the ID of a local image
  [COMMAND]...  Command and arguments to run instead of the image's own command

Options:
      --read-only
          Mount the current directory read-only
      --keep
          Keep the container after it exits
      --no-tty
          Don't give the container a terminal
      --name <NAME>
          Name the container
  -t, --tty
          Give the container a terminal
  -i, --interactive
          Keep stdin open for later attach clients
  -e, --env <KEY[=VALUE]>
          Set an environment variable, or pass on the caller's with only KEY
      --env-file <FILE>
          Read environment variables from a file, before explicit -e overrides
      --stop-signal <STOP_SIGNAL>
          Override the image stop signal
      --stop-timeout <STOP_TIMEOUT>
          Seconds before SIGKILL, or -1 to wait indefinitely
  -l, --label <KEY[=VALUE]>
          Set a container label
      --label-file <FILE>
          Read label assignments before explicit label overrides
  -w, --workdir <WORKDIR>
          Working directory inside the container
      --entrypoint <ENTRYPOINT>
          Replace the image's entrypoint
      --network <NETWORK>
          Network mode: none, host, or a user-defined network [default: none]
      --network-alias <NETWORK_ALIASES>
          Add a network-scoped alias on a user-defined network
      --ip <IP>
          IPv4 address on a user-defined network with a configured subnet
      --dns <IP>
          Set a DNS server
      --dns-search <DOMAIN>
          Set a DNS search domain (`.` for none)
      --dns-option <OPTION>
          Set a DNS resolver option
      --add-host <HOST:IP>
          Add a host-to-IP mapping to /etc/hosts (IP may be host-gateway)
  -p, --publish <[IP:][HOST[-END]:]CONTAINER[-END][/PROTO]>
          Publish a container port or range (`/tcp` or `/udp`) on the host
  -P, --publish-all
          Publish every exposed port on a free loopback port
      --expose <PORT[-END][/PROTO]>
          Expose a port or range for --publish-all, in addition to the image's
  -v, --volume <[SOURCE:]TARGET[:OPTIONS]>
          Bind a host path or mount a named or anonymous volume
      --mount <SPEC>
          Attach a bind, volume or tmpfs mount (type=,source=,target=,readonly,...)
      --tmpfs <PATH[:OPTIONS]>
          Mount a tmpfs at PATH, with optional mount options
      --pull <PULL>
          Pull the image before starting or creating the container [default: missing] [possible values: always, missing, never]
      --insecure-registry
          Allow plain HTTP when pulling from a loopback registry
      --platform <PLATFORM>
          Use this image platform (`OS/ARCH[/VARIANT]`), pulling it if needed
      --restart <POLICY>
          Restart policy: no, on-failure[:MAX], always or unless-stopped
      --health-cmd <COMMAND>
          Command to run inside the container to check its health
      --health-interval <DURATION>
          Time between health checks (for example 30s or 1m30s)
      --health-timeout <DURATION>
          Longest time one health check may run
      --health-retries <COUNT>
          Consecutive failures needed to report the container unhealthy
      --health-start-period <DURATION>
          Startup time during which failed checks do not count
      --no-healthcheck
          Disable any health check the image defines
  -m, --memory <BYTES>
          Memory limit (for example 512m or 2g)
      --memory-reservation <BYTES>
          Soft memory limit
      --memory-swap <BYTES>
          Memory plus swap limit, or -1 for unlimited swap
      --cpus <NUMBER>
          Number of CPUs (for example 1.5)
  -c, --cpu-shares <SHARES>
          Relative CPU weight
      --cpu-period <MICROSECONDS>
          CPU CFS period in microseconds
      --cpu-quota <MICROSECONDS>
          CPU CFS quota in microseconds
      --cpuset-cpus <LIST>
          CPUs the container may use (for example 0-2 or 0,3)
      --cpuset-mems <LIST>
          Memory nodes the container may use
      --pids-limit <COUNT>
          Process limit, or -1 for unlimited
      --ulimit <TYPE=SOFT[:HARD]>
          Set a resource limit as TYPE=SOFT[:HARD]
      --shm-size <BYTES>
          Size of /dev/shm
      --cap-add <CAPABILITY>
          Add a Linux capability, or ALL
      --cap-drop <CAPABILITY>
          Drop a Linux capability, or ALL
      --privileged
          Grant every capability and lift the seccomp filter and path masks, within the rootless user namespace
      --security-opt <OPTION>
          no-new-privileges[=true|false] or seccomp=unconfined
  -u, --user <USER[:GROUP]>
          Run as USER[:GROUP], by name or numeric ID
      --group-add <GROUP>
          Add a supplementary group, by name or numeric ID
      --init[=<BOOL>]
          Run an init in the container that forwards signals and reaps processes [default: false] [possible values: true, false]
  -h, --help
          Print help
```

## `bocker start`

Start existing containers.

```text
Start existing containers

Usage: bocker start [OPTIONS] <CONTAINER>...

Arguments:
  <CONTAINER>...  

Options:
  -a, --attach                     
  -i, --interactive                
      --detach-keys <DETACH_KEYS>  Comma-separated keys for disconnecting from a terminal [default: ctrl-p,ctrl-q]
  -h, --help                       Print help
```

## `bocker stop`

Send a stop signal and wait before forcing shutdown.

```text
Send a stop signal and wait before forcing shutdown

Usage: bocker stop [OPTIONS] <CONTAINER>...

Arguments:
  <CONTAINER>...  

Options:
  -t, --timeout <TIMEOUT>  Seconds before SIGKILL. Use -1 for an indefinite wait [alias: --time]
  -s, --signal <SIGNAL>    
  -h, --help               Print help
```

## `bocker restart`

Stop and start one or more containers.

```text
Stop and start one or more containers

Usage: bocker restart [OPTIONS] <CONTAINER>...

Arguments:
  <CONTAINER>...  

Options:
  -t, --timeout <TIMEOUT>  Seconds before SIGKILL. Use -1 for an indefinite wait [alias: --time]
  -s, --signal <SIGNAL>    
  -h, --help               Print help
```

## `bocker rm`

Remove containers.

```text
Remove containers

Usage: bocker rm [OPTIONS] <CONTAINER>...

Arguments:
  <CONTAINER>...  

Options:
  -f, --force    Kill running containers before removal
  -v, --volumes  Remove anonymous volumes associated with the container
  -h, --help     Print help
```

## `bocker kill`

Send a signal to one or more running containers.

```text
Send a signal to one or more running containers

Usage: bocker kill [OPTIONS] <CONTAINER>...

Arguments:
  <CONTAINER>...  

Options:
  -s, --signal <SIGNAL>  Signal to send [default: KILL]
  -h, --help             Print help
```

## `bocker wait`

Wait for containers and print their exit codes.

```text
Wait for containers and print their exit codes

Usage: bocker wait <CONTAINER>...

Arguments:
  <CONTAINER>...  

Options:
  -h, --help  Print help
```

## `bocker ps`

List containers.

```text
List containers

Usage: bocker ps [OPTIONS]

Options:
  -a, --all                 Show all containers, not only running and paused ones
  -f, --filter <KEY=VALUE>  Filter by name, label, status, ancestor and more (KEY=VALUE)
      --format <FORMAT>     Output a table, newline-delimited JSON, or a Go template
  -n, --last <N>            Show the N last created containers in any state [default: -1]
  -l, --latest              Show the last created container in any state
  -q, --quiet               Only print container IDs
      --no-trunc            Show full IDs and commands
  -s, --size                Show the size of each container's changes and image
  -h, --help                Print help
```

## `bocker inspect`

Show details of containers, images, networks and volumes.

```text
Show details of containers, images, networks and volumes

Usage: bocker inspect [OPTIONS] <NAME>...

Arguments:
  <NAME>...  

Options:
  -f, --format <FORMAT>  Output a Go template's text for each object, or compact JSON (json)
      --type <TYPE>      Look only for this type: container, image, network or volume
  -s, --size             Show the sizes of containers' files (SizeRw and SizeRootFs)
  -h, --help             Print help
```

## `bocker exec`

Execute a command in a running container.

```text
Execute a command in a running container

Usage: bocker exec [OPTIONS] <NAME> <COMMAND>...

Arguments:
  <NAME>        
  <COMMAND>...  

Options:
  -i, --interactive          
  -t, --tty                  
  -u, --user <USER[:GROUP]>  Run as USER[:GROUP] within the container's ID mapping
  -h, --help                 Print help
```

## `bocker logs`

Read stdout and stderr captured from a detached container.

```text
Read stdout and stderr captured from a detached container

Usage: bocker logs [OPTIONS] <NAME>

Arguments:
  <NAME>  

Options:
  -f, --follow  Stream new output until the container stops
  -h, --help    Print help
```

See also: [Environment variables](environment.md) · [Errors and exit codes](errors.md) · [Differences from Docker](../concepts/docker-differences.md)
