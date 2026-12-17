# BuildKit check

The time-boxed check from PLAN: can `docker build` work against Bocker without `DOCKER_BUILDKIT=0`, and how? Run on the Linux x64 cloud host with Docker CLI 29.9.3 (buildx v0.39.0, Compose v5.7.1), BuildKit v0.35.2, RootlessKit v2.3.6, youki v0.8.0 and runc 1.5.3, as a regular user with a subordinate ID range (`tester:100000:65536`). The host has cgroup v1.

## What `docker build` asks Bocker for

A logging proxy in front of `bocker system service` recorded the requests.

1. buildx's default builder uses the **docker driver**. It sends `POST /grpc` with `Upgrade: h2c`, expecting dockerd's built-in BuildKit.
2. When `/grpc` answers 404, buildx falls back to the **docker-container driver**. It looks for a `buildx_buildkit_default` container, pulls `moby/buildkit:buildx-stable-1` through `/images/create`, and would run it as a privileged container through Bocker's API.

To see what the docker driver needs beyond `/grpc`, a second proxy answered `/grpc` with 101 and piped the bytes to a real `buildkitd`. `docker buildx ls` then showed the builder running BuildKit v0.35.2, but `docker build` failed:

- buildx also opens `POST /session` (with the `X-Docker-Expose-Session-*` headers) to serve the client's session: the build context, credentials, secrets and SSH. `buildkitd` has no such endpoint. It takes the session as a `moby.buildkit.v1.Control/Session` gRPC stream, so `/session` would need translating, not piping.
- The solve asks for the **`moby` exporter**, which exists only inside dockerd, where it writes into dockerd's image store: `exporter "moby" could not be found`.

## Rootless `buildkitd` on this host

- `buildkitd --rootless` with `--oci-worker-binary buildkit-runc`, `--oci-worker-net host` and `--containerd-worker=false` starts inside `unshare -Urm`. The first `RUN` step then fails, because busybox has files owned by 65534 and a one-ID user namespace can't map them.
- Under `rootlesskit --net=host --copy-up=/etc --disable-host-loopback`, with the user's subordinate IDs (`newuidmap` from the `uidmap` package), the same build runs: busybox is pulled, `RUN echo hello` prints `hello` in a real container, and the result exports as a Docker archive that `bocker load` accepts.
- **youki as the worker fails here**: rootless youki tries to create `/sys/fs/cgroup/cpuset/<id>` on cgroup v1 and gets permission denied, where runc skips cgroups it can't create.

## youki as the worker on cgroup v2 (the guest image)

Bocker's guest image (Alpine 3.22, Linux 6.12, cgroup v2 with a delegated cgroup) now carries `buildkitd` and `buildctl` from the pinned v0.35.2 release and RootlessKit (first Alpine's package, now the upstream v2.3.6 release, as in the npm packages). Its self-test, on x86-64 and arm64 under QEMU, runs as the unprivileged `bocker` user:

```sh
rootlesskit --net=host --copy-up=/etc --disable-host-loopback \
  buildkitd --rootless --addr unix://$XDG_RUNTIME_DIR/buildkitd.sock \
  --oci-worker=true --oci-worker-binary=/usr/local/bin/youki \
  --oci-worker-net=host --containerd-worker=false
```

It builds a Dockerfile with a `RUN` step twice: once exported as a Docker archive that `bocker load` loads and `bocker run` runs, and once to a local directory. Both print the line the `RUN` step wrote, so **Bocker's patched youki works as BuildKit's worker on cgroup v2**, and Bocker doesn't need to ship runc.

- `--oci-worker=true` is required. With the default `auto`, `buildkitd` looks only for `runc` or `buildkit-runc` on `PATH`, logs `skipping oci worker, as runc does not exist` and exits with `no worker found`, whatever `--oci-worker-binary` says.
- BuildKit's release archive has no licence file, so the build script fetches `LICENSE` at the same tag, checks its pinned digest and installs it in `/usr/share/licenses/buildkit/`, next to youki's.

## Packaging: optional npm packages

BuildKit reaches Linux hosts through npm, not downloads from GitHub, so it installs wherever npm does, including networks that block `github.com` but mirror npm (Artifactory, Nexus, Verdaccio), and lockfiles record its integrity.

- `@sugatoray-ai/bocker-buildkit` is installed on request (`npm install --global @sugatoray-ai/bocker-buildkit`). It has `os: ["linux"]` and pins `@sugatoray-ai/bocker-buildkit-linux-x64` and `-linux-arm64` as exact-version optional dependencies, as the main package does for Bocker's binaries. The main package doesn't depend on it, so ordinary installs don't download about 45 MB they may never use.
- Each platform package carries the unmodified upstream `buildkitd` and `rootlesskit`, their `LICENSE` files and a `THIRD_PARTY.md`; `package.json` records the versions in a `bocker` field. Packed sizes: 46 MB (x64) and 43 MB (arm64). `buildctl` stays out, because buildx talks to `buildkitd` itself.
- `scripts/buildkit.pins` holds the versions and SHA-256 digests for both architectures and both licences. `scripts/fetch-buildkit.sh x64|arm64` checks every download against them and writes `native/buildkit-linux-<arch>/`; `scripts/stage-buildkit-package.cjs main|linux-x64|linux-arm64` copies them into the checked-in package folders `src/platform-packages/bocker-buildkit*/`. The guest image takes the same files (plus `buildctl` for its self-test), so it now uses upstream RootlessKit v2.3.6 instead of Alpine's package, and its build no longer reaches GitHub.
- **Finding it.** The npm launcher resolves `@sugatoray-ai/bocker-buildkit-linux-<arch>` beside the main package and passes its directory as `BOCKER_BUILDKIT_PACKAGE` (keeping one the user set). `src/buildkit.rs` takes each of `buildkitd` and `rootlesskit` from `BOCKER_BUILDKITD`/`BOCKER_ROOTLESSKIT`, that package (its `package.json` must name this platform and Bocker's exact version, and a missing binary is an error rather than a fall-through), a checkout's `native/buildkit-linux-<arch>/`, then `PATH` (the guest image). `bocker buildkit info` reports the result and notes versions other than `scripts/buildkit.pins`, which Bocker embeds.
- **Naming: `bocker buildkit`, not `bocker buildx`.** `docker buildx` is a client-side plugin that manages builder instances and their drivers; `docker buildx inspect NAME` reports one builder from buildx's own state. Bocker's command manages the `buildkitd` process itself, which dockerd does for its built-in BuildKit with no user command. So Bocker keeps daemon management in its own namespace (`bocker buildkit info`, later `start` and `stop`, like `bocker system service`), and the Docker-compatible view is the real CLI's `docker buildx inspect bocker` and `docker buildx ls` once the remote builder is registered. A `bocker buildx` namespace would imply the rest of buildx (`ls`, `create`, `use`, `rm`, `--bootstrap`, drivers, `bake`) and print output Docker never prints. `info` rather than `status`: it reports what is installed and, once started, the running state (PID, socket) too, rather than a second command.
- **Starting it.** `bocker buildkit start` runs the command above (RootlessKit with `--state-dir` in the store, `buildkitd --root` in the store's `buildkit/root`, youki beside Bocker as the worker) detached in its own session, with output to `buildkit/buildkitd.log`. One per store: it serves on `$XDG_RUNTIME_DIR/bocker/buildkitd.sock` (else `buildkit/buildkitd.sock` in the store) and records the RootlessKit PID, the socket and the RootlessKit path in `buildkit/buildkitd.json`. A record counts only while that PID is alive and still runs that RootlessKit, so a reused PID doesn't. `start` waits up to a minute for the socket (0.1 s here), reports the log's end if it exits first, clears a dead one's record and socket, and refuses a socket another process serves. `stop` sends SIGTERM, which RootlessKit passes on and after which `buildkitd` removes its socket, then SIGKILL after 15 seconds. It runs on demand rather than inside `bocker system service`, so `bocker build` can use it later without the Engine API.
- **Registering the builder.** `start` (fresh or already running) runs `docker buildx create --name bocker --driver remote --driver-opt default-load=true unix://SOCKET`, keeps an existing `bocker` builder with that driver and endpoint, and replaces one that points elsewhere. It never passes `--use`, so the user's own `docker build` keeps its builder. `docker build` ignores `buildx use`: in a Docker context it uses the builder named like the context. So the builder and the context `bocker` that `bocker system service` creates share the name. buildx refuses to create a builder named like an existing context but accepts the context afterwards, so when the context exists `start` removes it (`context rm -f`), creates the builder, recreates the context with the same host, and re-selects it if it was current. Outside that context it prints `--builder bocker` / `BUILDX_BUILDER=bocker`. Checked here with the real stack: `docker buildx inspect bocker --bootstrap` reports `running` and BuildKit v0.35.2, and with the service started first, `docker --context bocker build` and, after `docker context use bocker`, plain `docker build` (a Dockerfile without `RUN`, because of cgroup v1) load the image into Bocker with its label. Without `docker buildx`, `start` prints the `create` command.
- **No runc.** On cgroup v1 hosts youki can't be BuildKit's worker, but Bocker's own containers don't run there either, and cgroup v1 is being retired. If it matters later, the fix is in Bocker's youki patch (skip cgroups rootless youki can't create, as runc does), which would serve `bocker run` and BuildKit alike.

## What works today: a buildx remote builder

With rootless `buildkitd` running (runc worker) and Bocker serving the Engine API:

```sh
docker buildx create --name bocker --driver remote \
  --driver-opt default-load=true unix://$XDG_RUNTIME_DIR/buildkitd.sock --use
```

- Plain `docker build --build-arg WHO=remote -t viabk:1 ctx` (BuildKit, a cache mount, `ARG`, `COPY`, `LABEL`) builds on `buildkitd` and loads the image into Bocker. Bocker saw only `/_ping`, `/info`, `/images/load` (chunked) and `/images/json`. The image keeps BuildKit's three layers and per-step history, and `docker image inspect` shows the label.
- `docker compose build` loads `composed:1` the same way.
- Secrets, SSH, cache import and export and multi-platform output go straight between the client and `buildkitd`, so they need nothing from Bocker.
- `docker build` picked the builder only with `BUILDX_BUILDER=bocker`, because the Docker endpoint came from `DOCKER_HOST`. With a Docker context (slice E6), `--use` is stored for that context and no variable is needed. `bocker buildkit start` now does this registration itself (above).

## On demand: `bocker buildkit serve`

buildx's remote driver dials BuildKit's socket itself, so starting the Engine API on demand doesn't start BuildKit. `bocker buildkit serve` takes BuildKit's socket instead (its own, or one systemd passes from `bocker-buildkit.socket`) and stays small until a build connects: the first connection starts rootless `buildkitd` as `start` would, but on `buildkit/daemon.sock` in the store, and every connection is relayed byte for byte, so the gRPC stream (sessions, secrets, image export) is untouched. With `--idle-timeout` it stops `buildkitd` and exits once no connection has been open that long; systemd starts it again at the next build.

- Considered: socket-activating `buildkitd` itself (`--addr fd://`). RootlessKit re-executes into a user namespace and doesn't pass extra descriptors on, and `buildkitd` has no idle exit, so it would run forever once started.
- The builder is registered when the units are installed (`system service --install`), because a socket-activated `serve` runs only after buildx has connected, and buildx connects only to a registered builder.
- `serve` starts `buildkitd` only once a client sends bytes (buildx sends the HTTP/2 preface first), so status probes that connect and leave, and `bocker buildkit start` with the units installed, start nothing.
- Through the Bocker VM (E6), the guest runs `serve -H vsock://:2376` (no builder, no `serve.json`), and the host runs `serve --forward vsock://CID:2376`: the same listener and relay, but each connection that sends something is dialled to the guest instead of a local `buildkitd`. The builder is registered on the host's socket, and `default-load=true` makes buildx load the result through the Docker context, which `system service --forward` relays to the guest's Engine API, so the image lands in the guest's store. The forwarder connects once before listening and sends nothing, so a missing guest is an error while the guest starts nothing.
- `serve` blocks SIGTERM and SIGINT for a signal thread that stops `buildkitd`; `buildkitd` is started with no signal blocked, so `stop` and the idle exit can still end it.

## Options

| Option | Work in Bocker | Verdict |
| --- | --- | --- |
| A. Implement BuildKit's API in Bocker, over Bocker's builder | `/grpc` as HTTP/2 gRPC: `Control` (Solve, Status, Info, ListWorkers, DiskUsage, Prune) and the gateway `LLBBridge` that buildx drives, and `/session` as a gRPC client of the user's file sync (fsutil's DiffCopy), auth, secrets and SSH services. Status must stream BuildKit's vertex progress. Needs an HTTP/2 and gRPC stack (`h2`, `prost`, an async runtime), which Bocker has avoided so far. | Largest by far, and still Bocker's single-layer builder underneath. |
| B. Real `buildkitd` behind `/grpc` and `/session` (docker driver) | Pipe `/grpc`; translate `/session` into `Control/Session`; replace the `moby` exporter, either by rewriting the Solve request inside the HTTP/2 stream (HPACK and protobuf) or by building a patched `buildkitd`; then load the result into the store from `buildkitd`'s content store. | Works with no client setup, but needs gRPC plumbing and either stream rewriting or a BuildKit fork. |
| C. Real `buildkitd` as a buildx **remote** builder with `default-load=true` | Ship and supervise rootless `buildkitd` (with RootlessKit, or Bocker's own user namespace setup), and register the builder: the `docker buildx create` above, or writing buildx's builder files when E6 creates the Docker context. No new API. | **Verified here**: `docker build` and `docker compose build` work without `DOCKER_BUILDKIT=0`. |

**Recommendation: C**, set up with E6's Docker context, then B's `/grpc` pipe only if zero-setup builds still matter. Costs and open points:

- **Size.** `buildkitd` is 82 MB (38 MB gzipped), plus `buildkit-runc` (14 MB) or youki, which Bocker already ships, and RootlessKit (14 MB) unless Bocker sets up the namespace itself. It could be a separate optional npm package, fetched the first time it's needed.
- **youki or runc.** youki works as BuildKit's worker on cgroup v2 (proved in the guest image, above), so Bocker needs no runc there. Linux hosts with cgroup v1 would still need runc or a youki change.
- **Copying.** Each build sends the whole image to Bocker as a tar through `/images/load`. That is fine for small images and slow for large ones. Option B's content-store import, or sharing `buildkitd`'s store, would avoid it later.
- **Two builders.** `bocker build` keeps its own builder. Once `buildkitd` ships, `bocker build` could use it too, which would bring a layer cache and one layer per step to the CLI as well.
- **Requirements.** The Docker CLI needs buildx 0.14 or later for `default-load`, and the host needs subordinate IDs, as `run -u` already does.
