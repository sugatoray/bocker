# GAP_ANALYSIS.md — Known Gaps

Concrete list of what is NOT implemented yet, or is a known partial/simplified implementation. One line per gap, terse. Remove a line the moment it's closed — don't mark it done, delete it; `GAP_CONTEXT.md` keeps the historical reasoning if that's ever needed.

- The Engine API reaches the VM by `--forward` (bind mounts rewritten through `BOCKER_SHARES` and shown as host paths again, Docker socket mounts pointed at the guest's socket, BuildKit relayed by `buildkit serve --forward`), and on macOS and Windows it forwards to the Bocker VM by default (under WSL through a relay per connection, checked here with a stand-in wsl.exe and in the QEMU guest, not on Windows). BuildKit builds need `bocker buildkit start` and the `bocker` Docker context (`docker context use bocker`) or `--builder bocker`; without it, builds are classic (`DOCKER_BUILDKIT=0`). The service and BuildKit start on demand through systemd user units (`--install`), not yet checked on a host with a user systemd instance. Create ignores settings with no Bocker flag. Events cover only containers and images (no network, volume, exec, `commit` or `health_status` events); exec instances are lost when the service stops; identity tokens in `X-Registry-Auth` are ignored.
- The lifecycle tests leave `bocker internal-monitor attached` processes running after their temporary stores are removed.
- `bocker ps` has no `--filter`, `bocker images --digests` and `bocker image inspect` don't show registry digests, and `bocker rmi` removes images that containers use without asking for `--force`, although the Engine API does all three as Docker does.
- `bocker machine start` (vfkit) refuses a home folder whose path has a space or comma, and hasn't run on a Mac yet; Docker tools under WSL (named pipes, a `wsl.exe` relay per connection) haven't run with Docker on Windows, and WSL may stop an idle distribution, taking the guest service's in-memory state with it. On macOS, published ports appear on the Mac up to half a second after the guest listens.
- The macOS and Windows packages are built and unit-tested in CI but still need an end-to-end VM run on a Mac, and the Windows console code (raw input, Ctrl+C, resizing) hasn't been used interactively. The Windows on Arm package has run on no Arm Windows machine (CI only cross-builds and packs it). arm64 containers have run only in the emulated arm64 guest under QEMU, not on arm64 hardware. VM images aren't published (the release workflow is ready but hasn't run), so `machine fetch` needs `BOCKER_VM_IMAGE_URL` and `BOCKER_VM_IMAGE_SHA256` until they are.
- Non-root container users rely on subordinate ID ranges, `newuidmap` and `newgidmap`, which were not verified with the bundled runtime. Root filesystem files stay owned by the invoking user, so other container users see them as root-owned.
- Bocker reads Docker credential helpers and plaintext config entries, but `login` and `logout` change only its own store. Docker identity tokens are unsupported.
- `pull --platform` selects one platform per tag. `create` and `run --platform` work only for platforms the host runs, and search results from a registry catalog have no descriptions or stars.
- `manifest push` publishes lists only when every entry is in the list's own repository, because Bocker does not mount blobs across repositories. `manifest inspect` has no `--verbose` output.
- OCI archive loading selects one platform. Keeping and re-exporting a whole multi-platform index under one reference remains open.
- Volumes use only the `local` driver, with only host-folder options (`type=none`, `o=bind`, `device`; no comma in a `--mount volume-opt` value), `volume update`, bind propagation, SELinux relabeling or `--volumes-from`.
- Restart policies and health checks run in the detached monitor. Foreground runs without a TTY are neither restarted nor checked, nothing restarts containers after a reboot, `unless-stopped` behaves like `always`, and Compose `service_healthy` dependencies are unsupported.
- Signal forwarding covers the standard signals. Real-time signals are not forwarded, and the npm launcher's fallback for Node releases without execve forwards only TERM to `run` and `start`.
- Cgroup limits need delegated cgroup v2 controllers and were not verified with the bundled runtime. `--security-opt` accepts only `no-new-privileges` and `seccomp=unconfined`; seccomp profile files, AppArmor and SELinux labels, `--device`, `--sysctl`, `--oom-kill-disable`, block I/O weights and `--init` are unsupported. Containers start without Docker's default capabilities.
- Cgroup v1 hosts aren't supported: rootless youki can't run containers there or serve as BuildKit's worker, and Bocker doesn't detect it and say so yet.
- Stats estimates usage without a dedicated cgroup and reports zero for shared or unreadable network namespaces.
- Container copy uses the stored root filesystem. Live mounts and extended archive metadata need additional support.
- Dockerfile builds have no BuildKit and no layer cache (one flattened layer); cache mounts ignore `uid`/`gid`.
- Compose supports a subset of service configuration.
- Outbound access from user-defined networks covers TCP and UDP and needs `nft` with `tproxy` on the host; no ICMP (`ping`), and no UDP broadcast or multicast. Only the `bridge` driver exists, without `-o` options or IPv6. The embedded resolver ignores IPv6 `--dns` servers.
- Shared networking has not run on the bundled youki; it rests on youki joining namespaces by path (user to-do in PLAN.md).
- `ps` and `inspect` have no `--format` or filters, and `inspect` covers containers only, in Bocker's own layout. `ps` shows a container waiting to restart as `Exited` and lists only published ports.
- Port publishing forwards TCP and UDP. SCTP is rejected.

- npmjs.com showed empty README tabs for all 14 packages at 0.30.0 despite complete README content in the registry. Rendering needs verification after the next release.

See `GAP_CONTEXT.md` for the reasoning behind each entry.
