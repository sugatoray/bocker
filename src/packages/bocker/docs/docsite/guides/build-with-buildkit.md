# How to build with BuildKit

Install rootless BuildKit, so `docker build` and `docker compose build` build through Bocker.

`bocker build` doesn't need this: it has its own builder. BuildKit is for the Docker tools. It comes as a separate npm package for Linux (about 45 MB), and needs cgroup v2 and subordinate user IDs.

## Steps

1. Install the package:

   ```bash
   npm install --global @bocker/buildkit
   ```

2. Start the Engine API service (it creates the Docker context `bocker`) and BuildKit:

   ```bash
   bocker system service &
   bocker buildkit start
   ```

3. Build with Docker:

   ```bash
   docker context use bocker
   docker build -t my-app .
   ```

   Outside the `bocker` context, pick the builder with `docker build --builder bocker` or `BUILDX_BUILDER=bocker`.

4. Check and stop it:

   ```bash
   bocker buildkit info
   bocker buildkit stop
   ```

`bocker buildkit start` runs `buildkitd` in the background as you, in a user namespace set up by RootlessKit, with Bocker's runtime running the build steps. It serves on `$XDG_RUNTIME_DIR/bocker/buildkitd.sock`, logs to `buildkit/buildkitd.log` in Bocker's data folder, and registers the builder `bocker` with `docker buildx`, which loads each image into Bocker.

## Variations

### Start BuildKit on the first build

```bash
bocker buildkit serve --idle-timeout 10m &
```

This listens on BuildKit's socket, starts `buildkitd` on the first build, and stops it after ten idle minutes. With systemd, `bocker system service --install` (run after the package is installed) sets up both the Engine API and BuildKit to start on demand.

### Use your own binaries

Bocker takes `buildkitd` and `rootlesskit` from `BOCKER_BUILDKITD_PATH` and `BOCKER_ROOTLESSKIT_PATH` if set, then from the installed package (which must match Bocker's version), then from `PATH`.

## Troubleshooting

- **`BuildKit is not installed: no buildkitd found.`**: install `@bocker/buildkit`, or set `BOCKER_BUILDKITD_PATH` and `BOCKER_ROOTLESSKIT_PATH`.
- **`docker build` doesn't use Bocker's BuildKit**: you're in another Docker context. Run `docker context use bocker`, or pass `--builder bocker`.
- **No `docker buildx`**: `bocker buildkit start` prints the command to register the builder yourself.

See also: [Use Docker tools with Bocker](use-docker-tools.md) · [`bocker buildkit`](../reference/cli.md#bocker-buildkit) · [Dockerfile reference](../reference/dockerfile.md)
