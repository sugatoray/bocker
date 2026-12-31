# HANDOFF.md — Change of Guard

## Current state

**31 December 2026 (UTC).** All 14 packages are live on npm at 0.34.0. The [0.34.0 VM images](https://github.com/sugatoray/bocker/releases/tag/bocker-v0.34.0) are on GitHub. The next version is 0.35.0.

### Previously in 0.33.1

- **Three fixes from the Mac test of 0.33.0:** line endings in `run -it` (#184), the VM that stopped answering after many quick connections (#185), and the early prompt after Ctrl+C (#186). The Mac test confirmed all three.
- **#191** gives each `@bocker/*` package its own changelog, and **#193** adds the CLI tour.
- **#205** pins `musl` 1.2.5-r14, because Alpine removed r13 and the first VM image run failed. **#206** splits the arm64 boot test into two jobs that share the checks of `guest/selftest`, through the kernel argument `bocker.selftest=PART`. It also fixes the network holder, which refused containers that were slow to start.

Keep npm tarballs off GitHub releases to avoid storing the VM images twice.

The [desktop startup design](../design/desktop-vm-startup.md) covers automatic npm image selection, explicit download and npm overrides, forced refresh, agent readiness and forwarder reuse. Desktop help lists VM commands offline.

**29 December 2026, everyday commands.** `version`, `info`, `system df`, `system prune`, `run --init` and Docker's `inspect` layout (a breaking change) are on `claude/project-thread-ou6523`, built on the branch of #104. All ran with real containers in the 0.32.0 VM image with this Bocker swapped in, under QEMU, and the VM self-test passed. Nothing ran on a Mac or on Windows.

PR #113 (on top of #115) gives containers seven default capabilities and subordinate IDs, so nginx, Apache and Redis run without flags. It adds `scripts/youki-setgroups.patch`, so it needs new VM images, and the guest self-test covers it.

## Preparing 0.35.0

Stack #269 adds the browser interface (#221 to #226) and the Mac acceptance script (#230). The release branch sets the CLI and all 14 npm packages to 0.35.0. Build the VM images and the npm packages from the same final commit on `master`. The acceptance test still needs both sets of artifacts.

## Released in 0.34.0

| PR | What it does | New VM images |
| --- | --- | --- |
| #194 | Aligned table columns, and help for every option of `run`, `create` and `workspace` | Yes |
| #215 | The version | Yes |
| #217 | Fast and clean `machine stop` on a Mac | Yes |
| #218 | `.dockerignore` for the repository | No |
| #219 | A tip when `build` has no context | Yes |
| #220 | Five example Dockerfiles; host names in `build --network host`; Dockerfiles with a byte order mark | Yes |
| #228 | Window resizes on a Mac | No, it is in the Mac client |
| #231 | `stop` and `kill` of a container that is being removed | Yes |

## Fast and clean `machine stop`, for 0.34.0

On a Mac, 0.33.1's `machine stop` took 30 seconds and then cut the VM's power. The VM ignored vfkit's `Stop`. Now the guest agent takes a `PowerOff` frame, and `guest/power` and `guest/shutdown` stop the containers, unmount the disk and power off. It needs new VM images. Checked under QEMU with the published 0.33.1 x64 image plus this branch's CLI and guest scripts: an idle VM stopped in about 3 seconds, and one with a container that ignores its stop signal in 16. Not run on a Mac. WSL's `machine stop` still uses `wsl --terminate`, which doesn't stop containers first.

## `stop` and `kill` during a removal, for 0.34.0

`stop` and `kill` failed, or waited until their timeout and then failed, when the monitor removed a `--rm` container at the same moment. `Store::state` now looks again while the runtime state disappears, and `has_ended` counts a missing state as ended. Listing containers skips one that is removed meanwhile. The tests force each moment with `NAME.removed` in the stand-in runtime of `lifecycle.rs`. `bocker restart` of a `--rm` container still fails, because the container is gone after the stop. On a Mac and on Windows this needs new VM images.

## Missing build context, for 0.34.0

`bocker build` without a context now adds a tip to clap's error: what `<CONTEXT>` is, and to add `.` for the current folder. `explain` in `src/cli.rs` does this, so later tips for usage errors can go there. On a Mac and on Windows the guest writes the error, so it needs new VM images.

## Browser interface

The browser tests wait for Playwright to hold each events request. At the end of each check they abort the outstanding streams before removing the handlers. A 350 ms delay in the events request reproduced the original timing failure.

The browser interface is in the 0.35.0 changelog. The user approved the core on 31 December 2026, and added the folder rule. [The proposal](../../meta/notes/bocker-ui/PROPOSAL.md) has the design and the threats; `meta/MAINTAINERS.md` (Browser interface) has the code and how to add a section.

- **Built:** `bocker ui` in both builds, with its protections, all core screens, folder sharing, the VM's state, start and stop, and the Explore section from branch `claude/project-thread-4zgng6`.
- **Checked:** 15 attack and action tests (`desktop_ui.rs`), the VM part against stand-in vfkit and wsl.exe (`machine.rs`), and the whole page in Chromium (`make test-ui`), all on Linux.
- **VM shell,** on a branch of its own on top: a shell inside the VM, which the user asked for on 31 December 2026. The proposal has its security design. The VM image must come from the same build, because the guest's Bocker runs it. Its themes are in `terminal.json`, which the user or the page edits.
- The dashboard and VM shell passed the browser tests in Chromium and WebKit on Linux with stand-in VM responses.
- **Light and dark themes,** and settings behind a gear, are on the dashboard branch. `desktop/ui/theme.css` and `desktop/ui/theme.js` are shared with the registry dashboard.
- **Tests:** the user asked for red and green TDD, and for tests of all screens (31 December 2026). `PARTS` in `desktop_ui.py` covers the rarer states.
- **Folders:** branch `claude/project-thread-7dvw6x`, last in the stack, on the themes branch. It moves `src/ui.rs` and `src/ui/` to `src/desktop/`, and renames the client from `src/desktop.rs` to `src/client.rs`. Nothing else changes. A change made on a lower branch in `src/ui/` must reach `src/desktop/ui/` when it is merged.
- **Left:** a check on a Mac and on Windows with WSL2. Then CPU and memory, and a terminal in a container.

## Browser interface: Explore and My registry, for after 0.34.0

Branch `claude/project-thread-4zgng6`, pull request #221, on top of `claude/project-thread-sn7z55`, pull request #222, which holds the page frame and server of `bocker ui`. The user chose Docker Hub plus their own registry as the first scope.

- **Explore:** `src/hub.rs` answers `/api/hub/search`, `/repository` and `/tags` from Docker Hub without credentials, also in the client build. `src/hub/ui/explore.js` shows them, and `make test-explore` checks it with a stand-in Docker Hub.
- **My registry:** `src/hub/ui/registry.js` shows the repositories, tags and image details of `bocker registry serve`, and deletes tags. It uses the registry's own accounts and browser API through `/api/registry/`. The sign-in stays in the page's memory. `make test-registry` checks it with a real registry, not as root.
- **Tests:** the browser tests also cover late, empty and failed answers, the Markdown of image descriptions, the clipboard, many tags at once, and an account that stops working. Each was checked by breaking the code.
- **Left:** a check on a Mac with the real VM. The page finds the registry only on the port in `BOCKER_REGISTRY_PORT` (default 5000), not one from `registry serve --port`, and only over HTTP.
- **Themes:** branch `claude/project-thread-4zgng6-themes`, on #221 and the dashboard branch (#224). `desktop/ui/theme.css` and `desktop/ui/theme.js` serve `bocker ui` and the dashboard of `bocker registry serve`. The browser tests check the contrast of all text in both themes (`tests/packages/bocker/themes.py`).

## Terminal newlines, for 0.33.1

`run -it`, `attach` and `compose run` showed each line further to the right, in 0.32.0 and 0.33.0, on every platform. The cause is in youki (WISDOM). The new `scripts/youki-terminal-newlines.patch` fixes it. It ran in the published 0.33.0 x64 VM image under QEMU with only youki swapped, through the CLI, the vsock bridge, Compose and the Docker CLI. It needs new VM images, and an older `youki-<arch>` artifact is refused. The guest self-test covers it. Nothing ran on a Mac or on Windows.

## Verification

- On an Apple silicon Mac, published 0.32.0 booted Linux but timed out. A temporary vfkit wrapper using `connect` for all three services restored Engine API ping and an Alpine run. A later agent refusal coincided with nine forwarders. The cause of the refusal remains uncertain.
- Before the version bump, native macOS arm64 and Windows x64 builds used the published 0.32.0 VM packages without contacting the test mirror. Explicit download with `--force` fetched every asset. macOS reused one forwarder and detected a missing agent with a stand-in VM because nested virtualization was unavailable. Windows coverage here stopped at image fetch.
- Linux passed 94 full and 21 client unit tests, the 37 machine tests against both builds, Clippy and formatting. After the bump, the CLI reported 0.33.0 and 121 npm, 37 machine and nine dashboard tests passed.

**29 December 2026, on top of #104.** A review of #104 found that a stale `vfkit.pid` could make `machine stop` kill another process, that vfkit loses the end of a connection, and that commands failed while the VM booted or was busy. All three are fixed with regression tests. The lost end is a possible cause of the unexplained agent outage: in a simulation with vfkit's proxy library, about 450 abandoned connections ended the guest agent with "Too many open files", while 39,600 forwarder polls left nothing behind. Only a Mac can confirm it.

## Runtime fixes for 0.33.0 (branch `claude/project-thread-n32ak4`)

The first run of networks, Compose, restarts and `--user` on the real youki, in the VM image under QEMU, found five bugs in 0.32.0: `-p` with named networks, Compose or `--user`; restart policies of containers that exit at once; a race in short networked runs; garbled `state.json` files that made `rm -f` fail for good; and `exec` and health checks with `--user`. All are fixed with a failing test first, and the guest self-test now covers them (x64 only so far). Two of the fixes are new youki patches, so an older `youki-<arch>` artifact is refused.

## Build cache and events

- `bocker build` caches layers, and the event log covers networks, volumes and execs. Both ran with the real youki in the 0.32.0 VM image under QEMU, with this branch's `bocker` in it.
- `Bocker upstream check` ran for the first time on 29 December 2026, by hand ([run](https://github.com/sugatoray/bocker/actions/runs/52455495133)). None of its eight advisories affects Bocker: the four of BuildKit were misread ranges, now fixed in the script, and the four crate flaws can't be reached in youki (GAP_CONTEXT). The first scheduled run is Monday 4 January 2027, 04:23 UTC. It will open an issue for the crate flaws and the new releases.

## Hard links in built images

`bocker build` gave each name of a hard-linked file a full copy, because `tar`'s `append_dir_all` doesn't know links. One `COPY` onto `busybox:1.37` made an image of 417 MB; it is now 4.4 MB, as large as the unpacked base. The fix is on top of #164. It ran with the real youki in the 0.32.0 x64 VM image under QEMU, with the layer cache. It changes only the `bocker` program, which is also in the VM images. Images built earlier stay large until they are built again.

## CLI tour

`src/packages/bocker/docs/cli-tour/cli-tour.html` shows recorded sessions and the help of every command. `scripts/create-cli-tour.cjs` builds it (`npm run tour`, `tour:help`, `tour:record`). `npm test` fails if the help lacks a command or option of `src/cli.json`. The recording is of 0.34.0 (commit 7c8b4a1), with the youki of 0.33.1, which has the same patches. Nothing of it ships in npm or goes into the VM image.

Other commands still have options without help, such as `exec -it`, `build -f`, `start -a` and `compose up --build`.

## Security policy

PR #164, on top of #162, adds `SECURITY.md` to the root and to all 14 npm packages, and a root `CONTRIBUTING.md` that every README links to. `SECURITY.md` links to GitHub's private report form. The user chose this form and turned on private vulnerability reporting on 29 December 2026.

## Next steps

1. Do the [acceptance test](../../meta/UAT.md) with matching 0.35.0 packages on Apple silicon and Windows with WSL2, after these steps.
   - Build fresh VM images from the final revision before acceptance testing; the first arm64 check is a rehearsal run.
   - Start in a clean shell with no wrapper or host override. Run a container, check a bind mount and published ports, repeat commands concurrently and verify stop and restart. Expect one macOS forwarder per VM.
2. The order for 0.35.0, from the [publishing guide](../../meta/PUBLISH.md): the VM image run with a draft release, the npm run with `mode=stage`, the acceptance test with the files of those two runs, then the GitHub release, the 13 `@bocker/*` packages, and the launcher last. Check that both runs use the same commit, and that all 14 packages have a `CHANGELOG.md`. The user controls CI, merge and publication.
   - When it is live, change the published version in `meta/FEATURES.md`, tick the release in PLAN, and refresh the dashboard.
3. After 0.34.0, move to youki 0.9.0 around 21 January 2027, and to RootlessKit 3.x (PLAN has both).
4. Lock the actions of the workflows with `gh actions-lock` (PLAN). The user runs the tool. GitHub shows "No lockfile was found" until then; that is only a suggestion.
5. For a later release, update Rust, `uv.lock` or a bundled program before the VM image run, not between that run and the npm publish.

## Dependabot

`.github/dependabot.yml` (#166) is on `master`. A Dependabot change of `Cargo.toml`, `Cargo.lock` or `uv.lock` must not land between a VM image run and its npm run.

## Changelogs of the companion packages

Each of the 13 `@bocker/*` packages has its own `CHANGELOG.md`, and `bump-version.cjs` adds an entry for a new version. The old entries come from the published packages: youki changed in 0.32.0 and 0.33.0, while BuildKit, RootlessKit, vfkit and the macOS kernel are the same in 0.30.0 to 0.33.0. The user chose separate files with only the package's own changes. This changes `platform-packages.cjs` and the manifests of the VM packages, so it can't merge between a VM image run and its npm publish.

## CI and other open work

- **What CI runs on Linux, once asked:** all npm package tests, the Python tests, every Rust suite and the registry dashboard check.
- **`.dockerignore`** at the root applies only to builds from the top folder. Nothing in the repository builds from there yet. It leaves out `target` and `dist`, so an image that needs a built binary must build from another folder or change the file.
- **`dockerfiles/`** has five examples. All were built and run with the real youki of 0.33.1 and this branch's `bocker`. They showed that `RUN` with `--network host` had no `/etc/resolv.conf`, which is fixed in `builder/run.rs` for 0.34.0, so the Python and Node.js examples need that version. Two smaller gaps are in PLAN: `COPY --from` an image, and Ctrl+C on `run --rm` without `-t`. They ran only on Linux x64; `meta/UAT.md` has them as a step for macOS and Windows. `.gitattributes` keeps them LF, and `windows_line_endings_build_the_same_image` checks CRLF and byte order marks.
- **Known leak in a test:** `detach_keys_end_attach_without_a_terminal` (engine_api) leaves its container and monitor running. It is harmless in CI; PLAN has a ticket.
- **Deviation register:** entries for `ps`, `inspect`, `rmi` and Compose were checked against the code and Docker CLI 29.10.2 in this session. Most others were not.
- `bocker-ci-label.yml` deletes the skipped runs that other labels cause, so they don't hide a `run-ci` run (WISDOM). The `stop-ci` label or a `/stop-ci` comment cancels a PR's CI through the concurrency groups of desktop and lint.
- Desktop and lint are manually gated. Successful `run-ci` label runs can save caches for the same PR. Authorized `/run-ci` comments restore only. A manual run on `master` can seed caches for other PRs. [CI measurements](../../meta/notes/ci/CI_SPEEDUP.md)
- The desktop workflow tests the Linux client and engine, and uploads macOS and Windows packages. The npm workflow builds both full Linux packages in `npm-linux`.
- **cargo-deny ignores** in `deny.toml`: `chrono`, `rustls-pemfile` (via `tiny_http_dh`) and `unsafe-libyaml` (via `serde_yaml_ng`) are unmaintained with no upgrade; the user hasn't decided whether to replace them.
- **Ask first:** Engine API E6 (TLS); saved exec sessions; BuildKit for `bocker build`.
- **User to-dos:** run the arm64 build on arm64 hardware; phase 4 checks on a Mac, as part of the UAT (install the darwin package with the main tarball; vfkit flags, virtiofs, graceful `machine stop`, `-p` ports reaching the Mac); phase 5 checks on Windows with WSL2, also part of the UAT (the console: `-it` raw input, Ctrl+C, resizing); check rootless BuildKit with youki on a real cgroup v2 Linux host with `bocker buildkit start`; run `bocker system service --install` on a host with a user systemd instance and check that the first `docker version` starts Bocker and the first `docker build` starts BuildKit.
- **Cloud environment threads:** ECR Public rate-limited the test pulls, so its layer CDN host isn't allowed yet; `registry.k8s.io` and MCR pick regional hosts, so a session from another region may need one more host (add it to the environment and the YAML together).
