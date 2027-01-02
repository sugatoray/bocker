# Bocker on Linux, macOS and Windows from one npm install

Status: accepted. Phases 1–3 are built. Phases 4 (macOS) and 5 (Windows) are in progress: the VM image download, the vfkit driver and the WSL driver are built.

## Goal

`npm install --global @sugatoray-ai/bocker` should give a working `bocker` command on Linux, macOS and Windows, much as Docker Desktop gives a working `docker` command. Users should not have to install or configure a virtual machine by hand.

## Why macOS and Windows need a Linux VM

Containers are a Linux kernel feature: namespaces, cgroups, overlay and bind mounts, and netfilter. macOS has none of these. Windows has its own container model, which Linux images can't use.

Docker Desktop handles this with a hidden Linux virtual machine. The `docker` command on macOS or Windows is a client, and the engine runs inside the VM. Podman (`podman machine`) and Lima work the same way. Bocker will too.

- **Bocker on Linux** is the engine and runs containers directly, as it does today.
- **Bocker on macOS and Windows** is a client. It starts a managed Linux VM when needed, and runs each command through the Linux `bocker` inside that VM.

Native Windows containers are a separate item in PLAN.

## Parts

1. **Per-platform npm packages.** These follow the pattern esbuild, Biome and swc use:
   - `@sugatoray-ai/bocker` holds the launcher (`bin/bocker.cjs`). It installs on every system. Its `optionalDependencies` name one package per platform, each pinned to the exact same version.
   - `@bocker/<platform>-<arch>` holds the native files for one platform. Its `os` and `cpu` fields mean npm installs only the package that matches the machine.
     - The Linux packages contain `bocker` and the bundled `youki`, which must sit side by side because Bocker finds `youki` next to its own executable.
     - The macOS packages contain the `bocker` client and vfkit; the Windows package contains `bocker.exe`.
   - The launcher looks for a binary in this order:
     1. `native/<platform>-<arch>/` inside the main package, for a developer checkout;
     2. the platform package, found with Node's module resolution, which also finds a platform package installed globally next to the main package.
2. **Linux arm64.** Apple Silicon VMs and arm64 Linux hosts need `aarch64-unknown-linux-musl` builds of Bocker and youki. `scripts/build-linux.sh <x64|arm64>` builds either, with pinned Alpine libseccomp packages for each architecture.
3. **The VM image.** This is a small Linux kernel and root filesystem containing Bocker, youki, `nft` and `uidmap`, set up with cgroup v2 and with unprivileged user namespaces allowed. It is published per architecture as a release asset with a SHA-256 checksum, and downloaded and verified on first use. It is too large for the npm tarball.
4. **The command bridge.** Bocker has no daemon, so the client sends each command line into the guest rather than calling an engine API. An agent in the VM runs the Linux `bocker` with those arguments. Input, output, the terminal (TTY with resize), signals and the exit code pass both ways. The client rewrites host paths in bind mounts, `--env-file`, build contexts and `-f` files to the paths where the guest sees them.
5. **VM management (`bocker machine`).** The first command that needs the VM starts it. Users only need `bocker machine` for `status`, `stop`, `rm` and resource settings.
   - **macOS:** Apple's Virtualization.framework, which is built into macOS 13 and later, through [vfkit](https://github.com/crc-org/vfkit) (Apache-2.0), the launcher Podman and CRC use. The user chose vfkit over calling the framework from Rust: vfkit's release binary is already signed with the `com.apple.security.virtualization` entitlement, so Bocker itself needs no Apple signing, and Bocker drives it with command-line flags, so the whole flow can be tested on Linux with a stand-in. The macOS packages carry vfkit beside `bocker`, as the Linux ones carry youki.
   - **Windows:** WSL2. The VM image is imported as a WSL distribution named `bocker` (`wsl --import`). Turning on WSL is a one-time step that needs admin rights. It is the only setup Bocker can't do for the user.
6. **File sharing.** macOS shares the user's home directory into the guest with virtiofs, at the same path. WSL2 already shows Windows drives under `/mnt/<drive>`.
7. **Port publishing.** On macOS the client listens on each published host port and forwards connections into the guest over vsock. WSL2 forwards `localhost` by itself.
8. **Foreign architectures.** On Apple Silicon, `--platform linux/amd64` images will run through Rosetta inside the guest, a Virtualization.framework feature. This is the last part.

## Phases

| Phase | Work | Verification |
|---|---|---|
| 1 | Per-platform packages, the launcher, Linux arm64 build support, and a clear message on macOS and Windows until the VM exists. | Here: launcher and packaging tests, `npm pack` of every package, and an arm64 build. |
| 2 | Build and publish the VM image with checksums. | Here: build it and boot it with QEMU where possible. |
| 3 | The command bridge and path rewriting, with the guest agent. | Here: client and agent over a Unix socket in place of vsock. |
| 4 | macOS VM management, virtiofs, the port forwarder and signing. | macOS CI builds it. End-to-end checks need a real Mac, because GitHub's macOS runners can't nest virtualization. Test-run by the maintainer on a cloud Mac; a user acceptance test remains. |
| 5 | Windows through WSL2. | Windows CI builds it. End-to-end checks need a Windows machine with WSL2. Test-run by the maintainer on a cloud Windows machine; a user acceptance test remains. |

## Phase 1 details

- The main package drops its `os` and `cpu` restrictions and no longer ships `native/`. Its `optionalDependencies` list `@bocker/linux-x64` and `@bocker/linux-arm64`, and, since slice 6 of phases 4 and 5, `-darwin-arm64`, `-darwin-x64`, `-win32-x64` and (later) `-win32-arm64`.
- `scripts/stage-platform-package.cjs <platform>` copies the binaries and the youki licence from `native/<platform>/` into the checked-in package folder `src/platform-packages/bocker-<platform>/`, whose `package.json` and `README.md` are written by hand (`scripts/sync-platform-packages.cjs` copies the version and other shared fields from the main package). It refuses to stage when a binary is missing or reports a different version, or when the folder's manifest names the wrong package, platform or files.
- The launcher's messages:
  - **macOS or Windows:** says that Bocker runs Linux containers in a managed Linux VM, that this VM support is still being built, and that a Linux VM (Lima, UTM, WSL2) works until then. Exit status 125.
  - **A supported Linux platform without its package:** names the missing package and tells the user to reinstall without `--omit=optional` (or `--no-optional`).
  - **Any other platform:** names the platform and lists the supported ones.
- **Tarball installs** before the packages are on the registry: install the platform tarball and the main tarball in one command. npm skips the optional dependency it can't fetch, and the launcher then finds the platform package next to the main package.

## Phase 2 details: the VM image

- `scripts/build-guest.sh x64|arm64` builds the image from Alpine 3.22 and `native/linux-<arch>/`. The packages come from `dl-cdn.alpinelinux.org` through a pinned `apk.static`. Every installed package is pinned in `guest/alpine-<arch>.lock` and checked against Alpine's signing keys. `--update-lock` resolves `guest/packages` again and rewrites the lock.
- The output in `dist/guest/linux-<arch>/`:
  - **The kernel:** Alpine's `linux-virt` kernel. On x86-64 it is `vmlinuz`. On arm64 it is `Image`, unwrapped from Alpine's EFI zboot file, because Virtualization.framework boots only an uncompressed arm64 kernel.
  - **`initramfs.gz`:** the whole root filesystem, which the VM boots.
  - **`rootfs.tar.gz`:** the same files, for `wsl --import` on Windows.
  - **`manifest.json` and `SHA256SUMS`:** the checksum and size of each file. The macOS and Windows clients will pin these to their own version.
- `scripts/guest-archive.py` writes both archives reproducibly. Names are sorted and timestamps come from `SOURCE_DATE_EPOCH`. Files are owned by root except `/home/bocker`, and `newuidmap` and `newgidmap` are setuid. Two builds give the same bytes, whoever runs them.
- The guest's `/init`:
  1. Copies the system from the initramfs into a tmpfs and switches to it, because the kernel refuses `pivot_root` from the initramfs and youki needs it.
  2. Mounts the kernel filesystems and cgroup v2, loads the drivers in `guest/modules`, and asks DHCP for an address.
  3. Keeps Bocker's data on the first virtio disk (`bocker.data=DEVICE` names another), formatting it with ext4 on first boot.
  4. Mounts each `bocker.share=TAG:PATH` virtiofs share at `PATH`.
  5. Hands over to busybox init, which keeps `bocker guest-agent --listen vsock:1024` running as the `bocker` user.
- **Cgroups:** rootless youki puts each container in a sibling of its caller's cgroup. So `/sys/fs/cgroup/bocker` belongs to the `bocker` user, with the cpu, cpuset, io, memory and pids controllers enabled, and Bocker runs in a leaf below it. Memory and CPU limits work in the guest.
- `scripts/boot-guest-qemu.sh` boots an image under QEMU, using KVM when it can. With `bocker.selftest=1` the VM runs a self-test and powers off:
  - it imports an image and runs a rootless container;
  - it checks a memory limit;
  - it runs a command through the bridge over vsock loopback.
- `tests/packages/bocker/test_guest_image.py` boots both architectures twice with the same data disk, to check that data persists. `bocker.selftest=containers`, `services` or `data` runs one part of the self-test.
- **Not yet done:**
  - Publishing: `.github/workflows/bocker-vm-release.yml`, run by hand, builds both images, boots them, bundles the sources of every package in them (`scripts/guest-release.py list` and `fetch`, into `bocker-vm-sources.tar`) and assembles the assets (`assemble`), printing the manifest pins; with `publish` it also creates a draft release. It hasn't run yet.
  - The client downloads them with `bocker machine fetch` (phase 4).

## Phase 3 details: the command bridge

- **The client.** `BOCKER_HOST=unix:///PATH` or `vsock://CID:PORT` makes `bocker` a client:
  - It sends the whole command line to `bocker guest-agent` and exits with the command's status.
  - The macOS and Windows builds will set the address themselves.
  - The protocol, path and client code use only portable APIs. The agent is Linux-only.
- **The protocol.** Each frame is a one-byte kind, a big-endian length and a payload (`src/bridge/protocol.rs`). One connection carries one command:
  1. The client sends a JSON `Hello`: protocol version, arguments, working directory, environment, and terminal size if it wants a terminal.
  2. Then it sends input, input end, resizes, and the signals HUP, INT, QUIT and TERM.
  3. The agent sends stdout and stderr, and ends with an exit status or an error.
- **The command in the guest.** The agent runs it as its own user, in a new process group:
  - **Terminal:** when the client's stdin and stdout are terminals and it is in the foreground, the command gets a terminal of the same size as its controlling terminal, so keyboard signals and `SIGWINCH` work as they do locally. Otherwise it gets pipes.
  - **Exit status:** a command killed by a signal exits with 128 plus the signal number.
  - **Disconnects:** if the client disconnects, the command gets `SIGHUP`.
- **Paths.** `BOCKER_SHARES=HOST=GUEST;...` lists the shared folders. The macOS and Windows clients will fill this in from the VM's shares.
  - The working directory is sent as the guest sees it, so relative paths work unchanged. A directory outside the shares becomes an empty one.
  - Absolute host paths are rewritten in `-v`/`--volume` sources, `--mount` sources, files given to `-f`/`--file`, `--env-file`, `--label-file`, `-o`/`--output`, `-i`/`--input` and `--project-directory`, the `build` context, the `import` archive, and local `cp` paths.
  - Bocker's own clap definition says which options take values, so option values and the container's command are never rewritten.
  - Windows drive paths are handled.
  - A path outside every share is refused, with exit status 125 for `run` and 1 for other commands, as Docker Desktop refuses unshared mounts.
- **The environment.** The client's environment is forwarded, because `-e NAME`, `--env-file` and Compose read it. Variables that describe the client machine (`PATH`, `HOME`, `PWD`, `SHELL`, `TMPDIR`, `USER` and others, `LD_*`, `DYLD_*`, `XDG_*`, `SSH_*` and `BOCKER_*`) are not.
- **Verification.** `tests/packages/bocker/bridge.rs` runs the client and agent over a Unix socket. The guest self-test runs the bridge over vsock in both architectures.

## Phases 4 and 5 details

Both phases share the VM image download and `bocker machine`. The slices, in order:

1. **The VM image download (built).** `bocker machine fetch` downloads the files its driver boots from: the kernel and `initramfs.gz` for vfkit, `rootfs.tar.gz` for WSL.
   - Release assets are named `bocker-vm-linux-<arch>-<file>` (flat, as GitHub releases are), under the tag `bocker-v<version>`. `BOCKER_VM_IMAGE_URL` names another base URL, for mirrors and tests.
   - `BOCKER_VM_IMAGE_SOURCE_TYPE` picks the source: when unset, [prefer an installed package](desktop-vm-startup.md) and otherwise download. `default` or `download` explicitly selects the release server. `npm` reads the files from `@bocker/vm-<platform>`, whose directory the launcher passes as `BOCKER_VM_IMAGE_PACKAGE_PATH`, makes no network request, and names the package to install when it is missing. Any other value is refused. The VM image packages (96 to 119 MB each) are installed on request and are never dependencies of the main package, since npm installs dependencies before Bocker could read the setting. Both sources go through the same checks.
   - The build pins the SHA-256 of `manifest.json` per architecture (`BOCKER_VM_IMAGE_SHA256_X64` and `_ARM64` at compile time, so the macOS and Windows clients are built after the VM images). `BOCKER_VM_IMAGE_SHA256` overrides it at run time; a build without a pin refuses and says so.
   - The manifest must match the pin, this Bocker's version and the machine's platform. Every file must match the manifest's size and SHA-256 while it downloads, into a temporary file that is kept only when it matches. Cached files are checked again and kept, so a second fetch downloads nothing and a damaged file is downloaded again.
   - Files live in `machine/guest/<version>-linux-<arch>/` under `BOCKER_HOME`, else Bocker's data directory (`%LOCALAPPDATA%\bocker` on Windows).
   - `BOCKER_MACHINE_DRIVER=vfkit|wsl` picks the driver; macOS defaults to vfkit and Windows to WSL. On Linux there is no machine, and `bocker machine` says so.
2. **The vfkit driver (built).** `bocker machine start [--cpus N] [--memory MiB] [--disk-size GiB]` fetches the image and creates the data disk once (a sparse raw `data.img`; default 64 GiB, half the CPUs and 4096 MiB, kept in `machine.json` for later starts; a different disk size is refused until `rm`). It runs vfkit (`BOCKER_VFKIT_PATH`, else beside `bocker`, else on `PATH`) detached, with `--bootloader linux,kernel=…,initrd=…,cmdline="console=hvc0 quiet panic=-1 bocker.share=home:$HOME"`, the data disk, a virtiofs share of the home folder (tag `home`), NAT networking, an entropy device, the console in `console.log`, vsock ports 1024, 2375 and 2376 as listening Unix sockets `agent.sock`, `docker.sock` and `buildkit.sock`, and its REST API on `vfkit.sock`.
   - vfkit's listening socket accepts connections before the guest is up, so `start` waits for a real answer: the agent runs `bocker --version` and exits 0 (`bridge::client::answers`). It gives up after `BOCKER_MACHINE_START_TIMEOUT` (120 s), hard-stops vfkit and names the console log. If vfkit exits first, its last output is the error.
   - `stop` asks the guest agent to power the VM off (`PowerOff`). The agent isn't root, so it writes to the pipe `/run/bocker-guest/power`, where `guest/power` waits. busybox init then runs `guest/shutdown`: it stops the containers, ends Bocker's processes and unmounts the disk. An agent of an older image refuses, and then `stop` sends `{"state":"Stop"}` to vfkit's REST API. After `BOCKER_MACHINE_STOP_TIMEOUT` (30 s), `stop` sends `HardStop`, then SIGKILL, and says that it cut the power. `status` shows the state (not created, stopped, starting, running), resources and sockets. `rm` refuses a running VM without `--force` and keeps the downloaded image.
   - A home folder whose path has a space or comma is refused for now: vfkit's comma-separated flags and the kernel command line can't carry it.
   - A machine folder (`$BOCKER_HOME/machine`, else Bocker's data directory) is refused when its path has a character that vfkit's sockets lose. vfkit 0.6.4 reads each `socketURL` as a URL and listens at `EscapedPath()`, so `é` becomes `%C3%A9`, and nothing answers at the path that Bocker knows. ASCII letters, digits and `/-_.~!$&'()*+:;=@[]` stay as they are. The stand-in vfkit encodes paths in the same way.
   - `stop` needs the start lock, which another command can hold during a download. After one second it says that it waits.
   - Tested on Linux with a stand-in vfkit (Python) that records its flags, runs a real `bocker guest-agent` on the agent socket and answers the REST state requests.
   - **Needs a Mac:** that vfkit boots the arm64 `Image` and x86-64 `vmlinuz` with these flags, the virtiofs share mounts, and vfkit ends when the guest powers itself off. vfkit's `Stop` presses a power button that the guest doesn't hear: the arm64 kernel has no `gpio-keys` driver.
3. **The WSL driver (built).** `bocker machine start` imports the root filesystem once as the distribution `bocker` (`wsl --import bocker <machine>\wsl rootfs.tar.gz --version 2`), runs the guest's `wsl-setup` as root, and waits until a command answers. `--cpus`, `--memory` and `--disk-size` are refused, because WSL sets them for every distribution in `%UserProfile%\.wslconfig`.
   - **The guest side.** WSL brings its own `/init`, so `guest/wsl-setup` does what rootless containers need from the VM's `/init`: cgroup v2 delegated to the bocker user (it mounts cgroup2 if nothing is mounted, and otherwise says to add `kernelCommandLine = cgroup_no_v1=all` to `.wslconfig`), `/run/bocker`, and unprivileged ping. It returns at once when that is already done. `guest/wsl.conf` makes `bocker` the default user, turns off systemd and keeps the Windows `PATH` out.
   - **Commands.** `BOCKER_HOST=wsl://bocker` runs each command through `wsl.exe -d bocker -u root -- /usr/local/lib/bocker-guest/wsl-agent`. That script runs `wsl-setup` (WSL may have restarted since `start`), moves itself into the agent cgroup, and runs `bocker guest-agent --stdio` as bocker, which speaks the bridge protocol on its standard input and output. No socket crosses the VM boundary. The agent keeps duplicates of those descriptors, close-on-exec, and points the originals at `/dev/null`, so containers left running don't hold wsl.exe's pipes open.
   - `stop` runs `wsl --terminate bocker`, `rm` runs `wsl --unregister bocker` (refused while running without `--force`), and `status` reads `wsl --list --running --quiet` without starting anything. wsl.exe writes its lists and messages in UTF-16LE, which Bocker decodes.
   - wsl.exe comes from `BOCKER_WSL_PATH`, `PATH` or `%SystemRoot%\System32`; without it, Bocker says to turn on WSL. Tested on Linux with a stand-in wsl (Python) that keeps distributions in a state file, prints UTF-16LE lists, checks the imported archive and runs a real `bocker guest-agent --stdio`.
   - **Needs Windows with WSL2:** the import and set-up on a real WSL2 kernel (cgroup v2 there, and how long the first command takes), and the drive shares (each drive to `/mnt/<drive>`, from slice 4).
4. **Client mode by default (built).** On macOS and Windows (or wherever `BOCKER_MACHINE_DRIVER` is set), a `bocker` command without `BOCKER_HOST` runs in the machine through the bridge, starting it first if it isn't running. `machine`, `guest-agent`, help and `--version` stay local, as do `system service` and `buildkit serve`, which run on the host and forward to the machine.
   - **Starting.** A start lock (`machine/start.lock`) makes concurrent commands start one machine. Progress ("Starting the Bocker VM...") goes to standard error, so a command's output stays clean, and a machine that can't start fails the command with "bocker: can't start the Bocker VM: …" (exit 125). vfkit starts with the settings in `machine.json`, or the defaults. WSL imports the distribution if it isn't there; WSL itself starts it on the first command, and `wsl-agent` sets it up each time.
   - **Shares.** vfkit shares the home folder at the same path (`$HOME=$HOME`), so paths outside it are refused with "PATH is not in a folder shared with the Bocker VM (HOME)". Under WSL each Windows drive maps to `/mnt/<drive>` (`C:\=/mnt/c;…`). `BOCKER_SHARES` overrides either.
   - **Docker tools.** `system service` and `buildkit serve` forward to the vfkit machine's Engine API and BuildKit by default, through the guest agent (`Service PORT`), starting it if needed, with the machine's shares. Under WSL no socket crosses the WSL boundary, so on Windows they serve named pipes (`npipe:////./pipe/bocker_engine` and `npipe:////./pipe/bocker_buildkit`, overlapped I/O, local clients only), and each connection runs `wsl.exe -d bocker -u root --exec /usr/local/lib/bocker-guest/wsl-relay PORT SHARES` (address `wsl://bocker:PORT`). The guest script sets up as `wsl-agent` does, moves into the service's cgroup leaf, and runs `bocker internal-relay engine|buildkit` as `bocker`, which starts `system service --host unix:///run/bocker/docker.sock` or `buildkit serve --host unix:///run/bocker/buildkit.sock` once (lock, PID file, log in `/run/bocker`), writes one ready byte (0x06), then carries the connection; Engine API connections go through the same forwarder as on macOS, here in the guest with the Windows drive shares, so `C:\...` paths in binds, mounts and volume devices become `/mnt/c/...` and replies show them as Windows paths. The host waits for the ready byte, so `system service` and `buildkit serve` fail at start when the guest service doesn't come up. Not yet: a keep-alive, so WSL may stop an idle distribution and its services, and the Docker context `bocker` on Windows.
   - Folders the machine creates (the Bocker data folder included) are private (0700), so the store opens them later.
   - Tested on Linux with the stand-ins: the vfkit stand-in now also runs a real `bocker system service` on its `docker.sock`, with a guest environment free of `BOCKER_*` (otherwise the guest's `bocker` would turn into a client of itself).
5. **Ports on macOS (built).** Bocker publishes a port in the guest (its port relay listens on the guest's `127.0.0.1` by default), so the Mac needs the same port. A forwarder (`bocker internal-port-forwarder DIR`, started detached when the VM starts, and again by the next command if it died; `ports.pid`, `ports.log`) asks the agent every half second which TCP and UDP ports listen on loopback or every address (bridge frames `Ports` and `UdpPorts`, answered with `Listening` from the guest's `/proc/net/tcp`, `tcp6`, `udp` and `udp6`; a UDP socket counts when it is unconnected), and listens on the same address and port on the Mac. Each connection becomes an agent connection that starts with `Dial ADDRESS`, answered with `Connected`, then `Data` frames both ways and an `End` frame at each side's end of input. The end is a frame because vfkit 0.6.4 loses it: its proxy (`inetaf/tcpproxy`) half-closes only connections with a `CloseWrite` method, and the vsock connection of `Code-Hex/vz` v3.7.1 has none. The guest then never learned that a client had left, and kept the connection. Each UDP client address becomes its own agent connection that starts with `DialUdp ADDRESS` (the agent binds a loopback socket and connects it to the target), answered with `Connected`, then one `Datagram` frame per datagram each way; a flow closes with `End` after 90 idle seconds (`UDP_IDLE`), as in Docker's userland proxy. All agent connections of the forwarder are streams of one lasting connection (`bridge/mux.rs`: the frame `Mux`, then `Open`, `StreamData`, `StreamEnd`, `StreamStop` and `Credit`, with a 256 KiB window per stream). The forwarder also listens on `relay.sock`, and commands, the Engine API and BuildKit reach the agent through it. They fall back to `agent.sock` while no forwarder serves it. The reason is vfkit 0.6.4: its proxy ends its accept loop at the first error and says nothing, so a socket with a burst of connections can go dead while vfkit runs on. With an agent of an older VM image, the forwarder opens a connection for each stream as before. A port the guest stops listening on is closed on the Mac; a host port already taken is reported once in `ports.log`; the forwarder exits once vfkit is gone, and `machine stop` stops it. `machine status` lists the forwarded ports. WSL forwards `localhost` itself and needs none.
   - Tested on Linux: the stand-in vfkit now runs the guest in its own user and network namespace (its own loopback), so a real `bocker registry serve` in the guest is reachable on the host only through the forwarder.
   - The stand-in guest also runs a UDP echo server, so the test sends datagrams from two clients through the forwarder and checks each gets its own replies.
   - Not yet: IPv6 and wildcard addresses checked on a Mac.
6. **Builds and packages (built).** The engine stays Linux-only; macOS and Windows get the client.
   - **The `engine` feature.** It is on by default, but `build.rs` sets `cfg(engine)` only when the target is Linux. Without it (macOS, Windows, or Linux with `--no-default-features`), `main.rs` builds the bridge client, path rewriting, splicing, `bocker machine` and `client.rs`: a small CLI with `machine`, `system service`, `buildkit serve` and the hidden port forwarder, whose help says the other commands run in the Bocker VM. Every other command goes there through the bridge before the CLI is parsed. On Linux, the client build says the VM runs only on macOS and Windows unless `BOCKER_MACHINE_DRIVER` is set (exit 125). The Linux-only crates (argon2, chrono, globset, gtmpl, ignore, regex, rustix, ruzstd, serde_yaml_ng, shell-words, tar, tiny_http) are optional dependencies of that feature, on Linux targets only.
   - **Path rewriting without the engine.** The client still needs the full CLI's grammar to know which arguments are paths. `src/cli.json` holds it (names, aliases, options and whether they take values, positionals, subcommands), and `bridge::paths::command` rebuilds a clap `Command` from it at run time. A unit test in the engine build fails when the file is stale (`BOCKER_WRITE_CLI_SCHEMA=1` rewrites it), and another checks that the rebuilt command rewrites paths as the live CLI does.
   - **Windows console.** The bridge client's terminal code has a Windows version: the console size, raw input with virtual-terminal sequences, Ctrl+C, Ctrl+Break and closing the window passed on as SIGINT, SIGQUIT and SIGHUP, and a resize check every half second. Windows reaches the VM only through WSL (`wsl://`); Unix sockets and vsock addresses are refused there.
   - **Packages.** `@bocker/darwin-arm64` and `-darwin-x64` carry `bocker` and vfkit v0.6.4 (one universal binary, signed by its project, pinned with its licence in `scripts/vfkit.pins` and checked by `scripts/fetch-vfkit.sh`), and `-win32-x64` and `-win32-arm64` carry `bocker.exe`. `scripts/build-desktop.sh <platform>` builds them: macOS binaries link against the macOS SDK, so only on a Mac; the Windows binary cross-builds with cargo-zigbuild (target `x86_64-pc-windows-gnu`, importing only Windows system DLLs and the Universal CRT; Arm: `aarch64-pc-windows-gnullvm`, the same imports). Staging, the prepack check and the launcher cover all six packages. CI only cross-builds and packs the Arm package: GitHub's Arm Windows runners aren't free for private repositories.
   - **CI.** `.github/workflows/bocker-desktop.yml` runs on pull requests that touch Bocker. Linux: the client build's unit tests, the machine suite against the client binary (`BOCKER_CLIENT_BINARY`) and the npm tests; beside it, one Linux job per Windows package cross-builds and packs it. macOS (both packages on Apple Silicon runners; darwin-x64 is cross-compiled, its unit tests only compiled, and its installed package run under Rosetta with an Intel Node): unit tests, the package with vfkit (its signature checked), then `npm install --global` of the packed tarballs, `bocker --version`, `--help` and `machine status`. Windows: unit tests, then the cross-built tarballs installed and run.
   - **Needs the user's Mac and a Windows machine with WSL2:** everything that boots the VM, because GitHub's macOS runners can't nest virtualization and its Windows runners don't run WSL2 distributions.

## Docker differences

Docker Desktop is a signed desktop app with a GUI, and the Docker CLI talks to the engine API over a socket. Bocker installs from npm, has no GUI, and passes command lines to the guest. `BOCKER_HOST` names a Bocker guest agent, not an Engine API socket, so Docker tools that set `DOCKER_HOST` or use `docker context` reach the guest through `bocker system service --forward` instead, which relays the host's Docker socket to the Engine API the guest serves on vsock port 2375, and points Docker socket mounts at the guest's own socket, as Docker Desktop does; `bocker buildkit serve --forward` does the same for BuildKit on vsock port 2376, so `docker build` builds in the guest. Host-folder volumes (`--opt device=PATH`) follow the shares in both directions too. The client also forwards its environment, which a Docker client doesn't send to the engine. `meta/DOCKER_DEVIATION.md` records these differences.
