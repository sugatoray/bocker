# Compare Bocker with real Docker

Checked on 1 January 2027 in a Cloud session. Use it to see Docker's exact output and exit status before you write a test.

## What works there

- **Docker:** the session has `docker`, `dockerd`, Compose and Buildx. `dockerd` runs as root without a bridge.
- **Bocker:** it runs real containers with the youki from npm, in a private mount namespace with cgroup v2.

## Start Docker

```sh
mkdir -p /tmp/dd
setsid dockerd --data-root /tmp/dd/root --exec-root /tmp/dd/exec --pidfile /tmp/dd/pid \
  -H unix:///tmp/dd/docker.sock --bridge=none --iptables=false --ip6tables=false >/tmp/dd/log 2>&1 &
export DOCKER_HOST=unix:///tmp/dd/docker.sock
docker pull alpine:3.22
```

Stop it with `kill $(cat /tmp/dd/pid)`.

## Start Bocker

1. Build it: `cargo build --locked` in `src/packages/bocker/`.
2. Get youki: `npm pack @bocker/linux-x64@0.35.0`, and unpack the archive in an empty folder.
3. Copy `bocker` and `youki` to a folder that a regular user can read, such as `/opt/par`.
4. Add a regular user: `useradd -m partest`.
5. Save this as `/opt/par/ns.sh`, and make it executable:

   ```sh
   #!/bin/bash
   mount --make-rprivate / && umount -l /sys/fs/cgroup && mount -t cgroup2 none /sys/fs/cgroup || exit 1
   mkdir -p /sys/fs/cgroup/par/leaf && chown -R partest /sys/fs/cgroup/par
   echo $$ > /sys/fs/cgroup/par/leaf/cgroup.procs
   exec setpriv --reuid partest --regid partest --init-groups env -i HOME=/home/partest \
     PATH=/opt/par:/usr/sbin:/usr/bin:/sbin:/bin HTTPS_PROXY="$HTTPS_PROXY" \
     SSL_CERT_FILE=/etc/ssl/certs/ca-certificates.crt BOCKER_RUNTIME=/opt/par/youki "$@"
   ```

6. Run a command: `unshare -m /opt/par/ns.sh bocker run --rm alpine:3.22 echo hi`.

## What it cannot show

- **Docker's `bridge` network and published ports:** `dockerd` has no bridge there.
- **Memory, CPU and PIDs limits:** the cgroup v2 mount has no controllers. The guest self-test checks them in the VM image.
- **Other container users (`--user`):** these need `newuidmap`, from the `uidmap` package.
- **`--init`:** the debug build is a dynamic binary. Use `scripts/build-linux.sh` for a static one.

## Docker's documentation

The session cannot open `docs.docker.com`. Use these instead:

- `docker COMMAND --help` of the installed version, which is the source of the reference pages.
- Web search with results from `docs.docker.com` only.
- The Compose file schema, which is inside the `docker-compose` binary (search for `"$schema"`).
