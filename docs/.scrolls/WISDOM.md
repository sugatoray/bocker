# WISDOM.md — Constraints, Traps, Ditches, and Wisdom

Hard-won lessons for this project. Read this LAST, right before editing code, so it's freshest in mind.

## Constraints — respect and conform to them
Things you must respect or conform to (external requirements, API contracts, platform limits).

- Keep the Bocker package and mirrored test tree inside `expt_create_bocker/`. Cargo's explicit `[[test]]` paths connect the two.
- A process can join a network namespace owned by another user namespace only by joining that user namespace first. Joining from the host user namespace fails with EPERM, and creating a sibling user namespace first fails with EACCES. Containers that share a network must therefore share a user namespace (see `docs/design/networks-b2.md`).
- `unshare(CLONE_NEWUSER)` and `setns` into a user namespace work only in a single-threaded process, so the network holder enters its user namespace first thing in `main`, before any thread starts. Network namespaces are per thread: `unshare(CLONE_NEWNET)` or `setns` on a spawned thread changes only that thread. A netlink socket, and `if_nametoindex`, act on the namespace of the thread that called them.
- Without `newuidmap`/`newgidmap`, a user namespace can map only its creator's own IDs, and `setgroups` must be denied first. It then stays denied for that namespace's whole life, so anything inside that calls `setgroups` gets EPERM.
- The Cloud host blocks the mount namespace operations youki needs, but allows unprivileged user and network namespaces, bridges, veth pairs and binding `127.0.0.11:53` inside a namespace. Network plumbing can be tested here as the `tester` user; youki itself cannot. `ip` isn't installed by default, so don't make Bocker or its tests depend on it.

## Traps — avoid them always
Specific bugs that have bitten this project before — avoid repeating them.

- Joining the container network namespace from the OCI pre-start hook failed with `EPERM`. Reserve host listeners first, configure loopback inside the container namespace, and attach the relay once the init process's namespace handles are accessible.
- A single read from stdin can return only part of a compression signature. Read up to four bytes before detecting gzip or Zstandard, then replay those bytes to the decoder.
- A bare hex prefix can also be an image name. Check named references first and propagate ambiguous lookups before deciding whether to pull.
- Youki expects the process working directory to exist. Prepare missing directories in the container root filesystem before starting, and leave image symlinks for the runtime to resolve inside the container.
- Modern Docker archives can include both a Docker manifest and an OCI layout. Use the Docker manifest for those archives to preserve their tag and platform behavior.
- `tempfile::tempdir()` creates directories with the process umask, but Bocker requires a private (0700) data directory. Point `BOCKER_HOME` at a `store` subdirectory that Bocker creates itself; otherwise tests pass only under umask 077.
- An automatic restart and a user `stop` can race: the monitor may decide to restart just before the stop lands, then launch a run nobody stops. The stop writes `stopped-by-user` and then briefly takes `restart.lock`, and the monitor checks the marker while holding the same lock, so the stop either prevents the launch or sees and stops the new run. Do not reuse the operation lock for this: an attached start holds it for the whole run.
- clap panics at startup ("Argument group name must be unique") when a subcommand variant flattens a struct of the same name, as `Action::Create(Create)` did once `Create` gained flags of its own. The variant is now `CreateContainer` with `#[command(name = "create")]`. Flags flattened into `Create` also reach `run` and `workspace`, so check for clashes: `workspace --read-only` already means a read-only workspace mount, so the root-filesystem `--read-only` is declared on `create` and `run` only.
- Never follow symlinks when reading account files from an image root filesystem: `/etc/passwd` or `/etc` can be links to host paths. `users::read_image_file` checks each directory with `symlink_metadata` and opens the file with `O_NOFOLLOW`, and a unit test pins this.
- Foreground `run --rm` has two removal paths: the monitor's `remove_exited` for TTY and detach runs, and `main.rs` after `start_attached` returns for plain runs. A cleanup change must cover both; the first anonymous-volume fix missed the second.
- `bocker build` and `import --change` keep separate Dockerfile instruction tables. `VOLUME` worked for `--change` but failed in builds until both called `image_config::add_volumes`, and the builder's own `EXPOSE` stored ranges unexpanded until it called `image_config::expose`. Share the parser whenever an instruction is added or changed.

- `setns` changes only the calling thread, and threads it spawns afterwards inherit the namespace. The port relay joins the container on its main thread, so UDP upstream sockets are created there (in `UdpRelay::receive`), never on a reply thread spawned earlier.

- The package README ships in the npm tarball, so links from it to experiment files outside `src/packages/bocker/` must be absolute GitHub URLs; relative links break on npm.
- Plain `nsenter --user=...` fails with "setgroups failed: Operation not permitted" in a namespace mapped without `newgidmap`. Use `nsenter --preserve-credentials`. Whether youki makes the same call is what `tests/packages/bocker/shared_namespace.sh` checks on a Linux machine.
- A helper process spawned by a long-lived Bocker process, such as the monitor, stays a zombie after it exits, because nothing reaps it. `networks::holder::spawn_detached` double-forks inside `pre_exec`: the middle process calls `_exit(0)` and init adopts the grandchild. `Command::spawn` still reports a failed exec, because its error pipe stays open until the grandchild execs.
- An integration test that starts a background helper must stop it even when an assertion fails. The `network_holder` suite uses a `Cleanup` guard that implements `Drop`. Check for leftovers with `pgrep -fa internal-network-holder`.
- The network holder, running in its own user namespace, gets `EACCES` reading `/proc/<pid>/ns/net` of a process outside that namespace, such as a test process. For `started`, treat that as "not a member" rather than an error; a real workload lives inside the shared namespace and is visible.
- Two code paths rewriting `config.json` at start (the port relay's hook and the generated network files) must share one read and one write. Separate rewrites would each read the file and the second would drop the first's change. `start_locked` reads once, applies both, and writes only when something changed.
- A Unix socket address holds at most 108 bytes, and test stores under `target/debug/.tmpXXXX/...` exceed it. `holder::SocketPath` reaches a long path through `/proc/self/fd/<directory fd>/holder.sock`. Any new Unix socket in the store needs the same.
- Once the holder has unshared its network namespace it can't go back: `setns` into the host's namespace needs privilege there. Anything that must talk to the host network, such as the DNS upstream socket, is opened before the `unshare`.
- `started` can lose a race with the monitor: a short-lived workload exits, the monitor sends `detach`, and the CLI's `started` then finds nothing attached, or a PID that is gone. Both mean the workload finished, so they are not errors. A PID that exists but is outside the member's namespace is an error.
- A fake runtime that ignores namespace paths makes networked tests fail in confusing ways, because the holder checks that the workload lives in the member's namespace. Both fakes now join namespaces given by path with `nsenter --preserve-credentials`.
- A fake runtime that wraps the workload in `nsenter` reports `nsenter`'s PID before `nsenter` has joined anything, so the holder's `started` check intermittently says "process N is not in the network namespace". Join in the forked child before exec (`preexec_fn` calling `os.setns`), as youki does, so `Popen` returns only once the PID is a member.
- Tests run Bocker with a `PATH` of `/no-external-container-engine`, and users' `PATH` often lacks `sbin`. Look up host tools such as `nft` on `PATH` and then in `/usr/sbin`, `/sbin`, `/usr/bin` and `/bin`.
- Mounts written into `config.json` at create stay there for every later start. Moving one to start time, as the host-network `resolv.conf` bind moved into `networks::files::apply`, must strip the old entry by its source. Otherwise the "a mount the user chose wins" check mistakes it for the user's and keeps it.
- With `br_netfilter` loaded on the host, a new network namespace starts with `bridge-nf-call-iptables` at 1, so IP prerouting hooks run for bridged frames at the bridge. `tproxy` then attaches its socket there, and IP input drops it: the datagram is delivered locally and counted as `NoPorts`. The prototype on a bare veth worked and the holder's bridge didn't. The holder writes 0 to the three `bridge-nf-call-*` files in its namespace. To debug delivery, use nft counters plus the `Udp:` line of `/proc/net/snmp`.

- youki fails with `pivot_root` EINVAL when `/` is the initramfs, because the kernel never lets a process pivot away from rootfs. The guest's `/init` copies the system into a tmpfs and runs `switch_root` before anything else.
- busybox `su` resets `PATH` to `/bin:/usr/bin`, so commands in `/usr/local/bin` vanish. Set `PATH` inside the `su -c` script.
- apk with `--quiet` makes `apk info -v` print bare names. Read pinned versions from `lib/apk/db/installed` (`P:` and `V:` lines) instead.
- Alpine's arm64 `vmlinuz-virt` is an EFI zboot file (`MZ`, then `zimg` with a gzip payload offset and size). QEMU boots it, but Virtualization.framework needs the uncompressed `Image`, so unwrap it at build time.
- GitHub access in Cloud sessions is per repository, so the build script's `codeload.github.com` download of youki is refused even when the host is allowed, while an anonymous `git clone` of the same public repository works. `git -c tar.tar.gz.command="gzip -cn" archive --format=tar.gz --prefix=youki-0.8.0/ v0.8.0` reproduces codeload's archive byte for byte, so the pinned digest still holds; pass it as `BOCKER_YOUKI_ARCHIVE`. Archive the tag name, not `HEAD`: the tag commit ID goes into the archive's header.

- The Docker CLI sends `start` only after the `wait` request's response head arrives, as `dockerd` flushes it at once. A `wait` that replies only when the container exits deadlocks `docker run`. Stream `wait`: head first, body at exit.
- A container that exits while its `start` holds the operation lock can't be removed by its monitor, which then gives up. Whoever holds the lock must finish the removal after letting go (`finish_removal`).
- After a container is removed, reading its bundle's files finds nothing, which looks like "never started". Anything that polls a container must check that the bundle still exists, or it waits forever for a container that ran and went between two polls.
- A FIFO opened read and write by the workload never reaches end of input. For `StdinOnce`, give the workload the read end only, and let one keeper process hold a writer that it closes when the client is done.

- To stream a long operation yet still answer a failure with an HTTP status, run it on a thread that sends progress over a channel, and wait for the first message before replying: an error first becomes the status, progress first starts the stream (`src/engine_api/pull.rs`).
- The Docker CLI sends `X-Registry-Auth` as base64url JSON, and `e30=` (`{}`) when it has no login. Treat an empty username as no credentials, so saved logins still apply.

## Ditches — bad patterns or decisions to avoid
Bad patterns or decisions to never take, and why they were rejected.

- (none recorded yet)

## Wisdom — best practices and Red/Green TDD

Best practices worth reusing.

- Before designing around kernel namespace behaviour, prove it with a short `unshare`/`nsenter` spike as an unprivileged user. Have each sleeper write its own PID to a file; guessing PIDs with `pgrep` picks the wrong process.
- Always use Red/Green TDD while developing or fixing code.
- Check each Docker deviation against the code before recording it. Writing `meta/DOCKER_DEVIATION.md` this way surfaced four undocumented differences (`-v` with a missing source, non-recursive binds, the `inspect` layout and the `ps` columns). Add or update the entry in the same change that alters behavior.
- The store lock is an `flock` on a new file descriptor each time, so taking it again while it is held blocks the same process. Functions called inside `create_record`, such as `ensure_volume` and `attach_mounts`, assume the caller holds the lock; only CLI entry points take it.
- Validate real container execution on a Linux host or VM that permits the required namespace mounts. The Cloud host can block those mounts even when image and CLI tests pass.
- Keep original image config bytes when ingesting images. The image ID hashes the bytes, and serializing equivalent JSON can change that ID on a save/load round trip.
- Hold the store lock during batch image removal and save the new index before reclaiming unreferenced config and layer files. A failed reference still allows the other requested removals to proceed.
- Keep image IDs from every container record during prune, including created and stopped containers. Retagging can change references without changing the image ID saved in a container record.
- Validate that the replacement container can start detached before interrupting a running process. When restarting an attached container, wait for its previous launch to release the operation lock before creating the replacement.
- The bundled runtime returns from detached mode at startup. Run it under a monitor to reap the workload and record its exit code. Keep records per execution so a waiting client stays attached to the right run across a restart.
- After reaping a detached monitor, reread the PID and final runtime state before judging the launch. Both can change during a single call to the state command.
- The monitor runs the runtime in foreground mode. Its PTY relay accepts a FIFO as stdin, so it can keep an interactive terminal alive across detached client sessions without an extra console socket.
- Detached output is stored as Docker-style multiplexed frames in `output.frames`. Start a follower on a frame boundary by walking headers from the start, because a reader can see a frame that is still being appended. Drain the monitor's pipes before writing the exit code, with a time limit because a background process can keep a pipe open.
- Foreground TTY runs launch under the detached monitor and then attach, so the client can detach without killing the runtime. Open the output follower before launching, or early output is skipped. For `--rm`, the client writes a marker after detaching and the monitor removes the container after the exit; each checks for the other's step, so whichever comes second removes it.
- Rust's runtime installs its own SIGSEGV and SIGBUS handlers to report stack overflows. Do not expect those bits to be clear in a process's caught-signal mask.
- Capture a test client's output in files when it can leave a child process running. An orphaned child that holds the pipes blocks `wait_with_output` forever.
- Resize a workload terminal by opening `/proc/PID/fd/0` with `O_NOCTTY` and applying `TIOCSWINSZ`. The bundled runtime keeps the PTY master in its relay, but the rootless workload runs as the invoking user, so its terminal is reachable without a control channel.
- The Docker attach client exits with status 1 after reading its escape sequence. Test the workload status separately. Wait for terminal echo before sending control keys in a pseudoterminal test.
- A rename changes only the display name. Address the runtime, monitor and filesystem with the immutable bundle key. Pin automatic cleanup to the original ID before a name can be reused.
- Some Linux kernels omit `/proc/PID/task/TID/children`. When PID namespace links cannot identify members, build the process tree from the parent IDs in stat. A process name may contain closing parentheses.
- Resolve container copy paths with Linux `openat2` and keep directory handles throughout the copy. Validate stdin archives in a private staging directory before modifying the container filesystem.
- Check the export output directory before creating a temporary archive. An archive inside the source filesystem would include the file currently being written.
- OCI archive descriptor digests verify stored blob bytes. The image config's diff IDs verify uncompressed layer bytes. Check both before registering an archive.
- Docker Hub's search API lives at `index.docker.io`, not at the `registry-1.docker.io` pull endpoint. Follow catalog `Link` headers only within the registry's origin, and stop once enough matches are found.
- Read Docker credentials only after a registry challenge, so anonymous pulls never run a credential helper. A selected helper is authoritative: "credentials not found" means anonymous, not a fallback to plaintext entries. Validate helper names before building `docker-credential-<name>`.
- Bocker refuses to create a container for a platform the host cannot run. Platform tests for `create` must request the host platform and use a foreign platform only for the local image being replaced.
- A registry index may reference only manifests in its own repository. Check entry repositories before publishing a manifest list, or the registry rejects the list after the request has been sent.
- Point `DOCKER_CONFIG` at a per-test path in registry tests, so a developer's Docker credential store cannot change authentication results.
- Preserve a registry upload session's query parameters when appending the blob digest. Publish the manifest only after the target repository confirms each blob is present.
- Record blob availability per repository even when several repositories share the same on-disk content digest. Verify a completed upload before adding it to that repository and validating references from a manifest.
- Take the registry's exclusive lease for garbage collection. Trace tags within each repository and union the reachable digests across repositories before reclaiming files. Make the pruned catalog durable before unlinking files so an interrupted sweep can be retried.
- Require explicit repository grants on HTTPS so enabling network access never widens an existing loopback user's permissions. Keep an empty grant map after revoking the final grant so the account stays restricted.
- The builder emits one flattened layer. Record Dockerfile steps separately in OCI history and attribute stored bytes only to the snapshot row.
- Docker's `ps` port column merges only runs where the host port equals the container port, emits a run as soon as it breaks, and lists every other mapping individually after the runs. Port the real `DisplayablePorts` algorithm rather than a plausible grouping.
- The monitor writes `exit-code` after the runtime already reports the workload stopped. Anything reading the exit code right after `stop` must wait briefly for it, or tests flake with a bare "Exited". Wait only for executions that have `started-at`, so older records without an exit code never stall.
- `compose up` stdout lists container names, and tests compare it. Print progress such as created networks to stderr, as Docker does.
- Keep `CHANGELOG.md` in [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) format with [SemVer](https://semver.org/) version numbers — start entries under `[Unreleased]` and cut a dated, versioned section only once there's an actual release/milestone.
- To reach the host network from a process that must leave it, start a thread before `unshare(CLONE_NEWNET)`: namespaces belong to threads, so that thread, and every thread it starts, stays in the host's namespace. The holder's outbound relay works this way, and sockets it creates can then be used from any thread.
- A rootless user and network namespace can run `nft` with NAT: a `redirect` rule plus `getsockopt(SOL_IP, SO_ORIGINAL_DST)` gives a userspace proxy every TCP destination without root on the host. Check the destination against your own subnets in the proxy itself; the rule's exclusion set is only an optimization.

- Ship native binaries the way esbuild does: a main package with a JavaScript launcher that installs everywhere, plus one package per platform with `os` and `cpu` fields, named in the main package's `optionalDependencies` at the exact version. npm skips an optional package it can't fetch, and Node's module resolution from the launcher also finds a platform package installed globally beside the main package. So `npm install -g ./platform.tgz ./main.tgz` works before anything is on the registry.
- Test a launcher's per-platform behaviour on one machine by overriding `process.platform` and `process.arch` with `Object.defineProperty` before requiring it, from `node -e '...' -- entry.cjs args`. Under `-e`, `process.argv[1]` is already the first argument after `--`.
- On an x86-64 host, `cargo zigbuild` (with `pip install ziglang`) cross-builds `aarch64-unknown-linux-musl` with C dependencies such as libseccomp, with no musl cross compiler installed.
- Smoke-test a cross-built arm64 binary with `qemu-aarch64-static BINARY`. youki then fails with "failed to seal /proc/self/exe: Exec format error", because it re-executes itself through the kernel, which can't run arm64 without binfmt. That says nothing about the build.
- Rootless youki puts each container in a sibling of its caller's cgroup (the parent of `/proc/self/cgroup` plus the container ID). To make limits work in a VM without systemd, give the user the parent cgroup with controllers enabled in its `cgroup.subtree_control`, and run Bocker in a leaf under it.
- A container doesn't see its own `memory.max` under Bocker, so check limits from outside: run it detached and read `/sys/fs/cgroup/<parent>/*/memory.max`.
- Test vsock code without a hypervisor's vsock device: inside a guest with `vsock_loopback` loaded, CID 1 reaches the guest's own listeners.
- Rewrite paths in a forwarded command line by walking the CLI's own clap definition (`Command::build`, then `get_arguments`, `get_action().takes_values()` and `is_trailing_var_arg_set()`), so option values and container commands are never taken for paths.
- Give a test-only `--exec PROGRAM` hook to an agent that runs commands, so `/bin/sh` scripts can test terminals, signals and input without the real workload.
- A Docker CLI without a daemon is a good Engine API test client: point `DOCKER_HOST` at the server and set `DOCKER_CONFIG` to a temporary directory. Bocker refuses to run as root, so start the service as the test user when trying it by hand.
- The Docker CLI parses every time field it receives, even ones it never shows: an empty `Created` on the predefined networks made `docker network ls` fail with `parsing time ""`. Send Docker's zero time (`0001-01-01T00:00:00Z`) for times that never happened. Also, `bocker create` prints the container's name, not its ID, so tests that need the ID read `bocker ps -aq --no-trunc`.
- Two images imported from the same tar have the same layer, so "its layers start with the ancestor's" matches unrelated images. The `ancestor` filter requires the exact image or a strictly longer layer list. Test fixtures that share a rootfs tar will expose this kind of shortcut.
- This crate's `chrono` has no `clock` feature: `Utc::now()` doesn't exist. Use `DateTime::<Utc>::from(SystemTime::now())`.
- Translate an API request into the CLI's own arguments and parse them with its clap definition (a `#[derive(Parser)] #[command(no_binary_name = true)]` wrapper that flattens the CLI's `Args` struct), so the API inherits every flag's validation and error. `POST /containers/create` does this; fields the parser can't express (`ReadonlyRootfs`, a full `Healthcheck.Test`) are set on the struct afterwards.
- Docker's `volume prune` (API 1.42 and later) removes only anonymous volumes unless the `all` filter is set, and only containers make anonymous volumes: an unnamed volume from `POST /volumes/create` gets a random name but isn't anonymous. Bocker already behaved so; a test that expected otherwise was wrong.
- Prune code that prompts and prints can't serve the API. Split it into a store function that removes and returns what it removed, and keep the prompt and output in the CLI.
