# HANDOFF.md — Change of Guard

## Current state

**Bocker 0.33.0 prepared for release.** On Apple silicon with the npm VM image, 0.32.0 booted Linux but timed out waiting for the agent. Switching all three vfkit ports to `connect` let the same installation run Alpine and answer the Engine API ping. Desktop help now lists VM commands offline. Desktop clients now prefer installed VM packages and support `machine fetch --force`. macOS checks agent readiness and reuses the forwarder. Verify startup without overrides on the next release.

**Bocker 0.32.0 is released** (checked on 28 December 2026):

- [#65](https://github.com/sugatoray/bocker/pull/65) is merged as `a356095`. Its issues, #66 to #96, are closed.
- The [GitHub release](https://github.com/sugatoray/bocker/releases/tag/bocker-v0.32.0) is public. Its VM images come from [run 52266621585](https://github.com/sugatoray/bocker/actions/runs/52266621585) on `master`, which took 11 minutes with the draft release.
- **All 14 npm packages** are at 0.32.0, with provenance from [run 52274252476](https://github.com/sugatoray/bocker/actions/runs/52274252476). The four macOS and Windows clients pin the VM images of the GitHub release. A test install from npm ran on Linux x64, and one for an Apple Silicon Mac got the right files. The macOS and Windows programs were not run.

Branch `claude/gallant-euler-qfpi6h` starts from `master` again. [#98](https://github.com/sugatoray/bocker/pull/98) is its open pull request, for issue #100 and its sub-issues #99 and #101 to #103: the draft release that `Bocker VM image release` makes lists the npm packages of its version (`scripts/release-notes.cjs`), and the run's summary shows the run ID, the inputs and a link to the draft. The summary of a `Bocker npm publish` run names the VM image run, the GitHub release and all inputs. Both summaries list the inputs from `toJSON(inputs)`, so a new input shows up by itself. None of these steps has run on GitHub: only tests with a stand-in for `gh` ran them. The user pasted the list into the 0.32.0 release by hand.

**Decided by the user:** the npm packages are not attached to the GitHub releases, because the VM images would be stored twice.

0.32.0 closes the five or six most important gaps, in the user's order of priority:

1. **`rmi` protects images in use**, with `--force`.
2. **Compose variables:** `.env`, `--env-file`, `env_file` and the `COMPOSE_*` variables.
3. **Compose `depends_on` conditions.**
4. **`ps --filter`, `--format`, `-n`, `-l`, `-s`, `inspect --format`, and image digests.** `GET /containers/json` honours `limit`.
5. **Compose profiles.** `x-` fields and YAML merge keys (`<<`) followed on the user's request.
6. **Cgroup v1 hosts** get an explanation.

Also in 0.32.0, at the user's request:

- **CI** runs all npm package tests.
- **Feature dashboard:** four statuses, set by the marks in `PLAN.md`. "Bocker on macOS and Windows" is UAT pending. Four partly built tickets are WIP (named networks, the Engine API server, the Engine API through the VM, and the deviation check). The assistant chose those four; the user has not confirmed them.
- **uv and pytest:** a root `pyproject.toml` and `uv.lock` hold the Python tools, the eight Python test files use pytest, and the four workflows that ran `pip install cargo-zigbuild` use uv. CI runs `make test-python`. It works on GitHub in all four.
- **Engine suites in CI:** `Bocker desktop` has a job that runs every Rust suite (`make test-rust`) and the registry dashboard browser check (`make test-dashboard`). It passed on GitHub at its [first run](https://github.com/sugatoray/bocker/actions/runs/52256236479), in about 3 minutes.
- **Faster VM image release:** the workflow builds and boots each architecture in its own jobs, and assembles the assets meanwhile. The user's [rehearsal run](https://github.com/sugatoray/bocker/actions/runs/52259239426) on this branch (at `8626169`, without `publish`) passed in 8 min 4 s; the two runs before the split took about 20 minutes. Both images booted and passed their self-test. The slowest steps are the compile of Bocker and youki (about 3.5 minutes) and the emulated arm64 boot (under 3 minutes).
- **One youki for each release:** the npm publish packs the youki of the VM image release run (`vm_run_id`) and compiles none. `scripts/youki-build.sh` refuses it when the build script or a patch differs. The user proposed this in place of a published prebuilt youki. A VM image run from before this change has no `youki-<arch>` artifact, so it can't be used. A real build and reuse passed locally on x64 and arm64: same bytes, and 60 to 83 seconds instead of 206 to 220. The user's [dry run of the npm publish](https://github.com/sugatoray/bocker/actions/runs/52261706260) (at `580b81b`, with the rehearsal's run ID) passed in 9 min 39 s; the two full runs before took about 13 min 25 s. It packed that youki without compiling it, the VM image check accepted the run, and all 14 packages went through the publish step as 0.32.0. Nothing was published.
- **The VM image must match the npm publish:** `scripts/check_vm_inputs.sh` compares the commit of the VM image run with that of the publish, and stops if a file that goes into the image or the VM packages changed, licence notices included. The image contains Bocker, so every new version needs a new VM image run first. The 0.31.0 run is refused, as it should be. The user had Devin review the PR: it found that the check missed `THIRD_PARTY.md`, which is fixed, along with two more missed files.
- **Pinned Rust:** `rust-toolchain.toml` holds 1.101.0 and explains its keys in comments, at the user's request. Every workflow and script uses it, and the VM image check compares it and `uv.lock`. The VM image run and the npm publish of a release must use the same `uv.lock`, pytest included; the user confirmed that. Linux x64 and Windows x64 were built with the pin; the rehearsal run built the VM images, with Linux x64 and arm64. The npm dry run built both macOS clients and the Windows clients with it.
- **`/proc` symlink fix:** in 0.31.0 with youki 0.8.0, a symlink in a volume, or one that a container left before a restart, let a mount replace the container's `/proc`. `scripts/youki-proc-mounts.patch` backports youki's fix, and the guest self-test covers both cases. No access to the host was seen; an escape was not tried. The user chose to stay on 0.8.0 with the fix. The assistant proposed to wait about 30 days before a normal youki upgrade; the user has not objected.
- **Weekly upstream check:** `bocker-upstream-check.yml` runs `scripts/check_upstreams.py` and keeps one GitHub issue. It starts only when it is on `master`. The crate check ran for real here. The GitHub API calls ran only against a stand-in, because this session can't reach other projects' API. It is on `master` now, but had not run by 28 December. Run it once by hand without `issue`, and read its summary. It should show youki 0.9.0 and RootlessKit 3.4.0.

Three fixes came up on the way: an attached container could lose its result with "Broken pipe", `rm` could fail with "Directory not empty", and the lifecycle tests left processes running. `SCROLLS.md` now has a rule for the notes of parallel subagents, which the user asked for. Three subagents (images, containers, Compose) did much of this work. Their notes and reports are merged into these scrolls, so nothing in `.trash/` is needed.

## Verification

- In the last full run (`make test-rust` as a normal user, in a clean clone of the branch), all Rust suites passed in 85 seconds after the build. `make test-dashboard` passed there too, with Chromium 159. They all passed again with the pinned Rust 1.101.0. `make lint` had failed on the client build since the Compose variables, because a test used `serde_yaml_ng` without a dev-dependency; that is fixed, and every part of it and `make clippy-cross` pass. In this Cloud session cargo-deny can fetch its database only with `git-fetch-with-cli = true` in a copy of `deny.toml`. The 121 package tests and 229 Python tests pass on #98. 4 Python tests are skipped without a VM image; they passed on x64 and arm64 images built with the `/proc` fix.
- `manifest_declares_the_minimum_rust_version_of_locked_dependencies` needs `cargo` on the test user's `PATH`. `make test-rust` supplies it.
- `events_record_container_controls` failed once in a full run (`stop` logged before `die`) and passed 60 of 60 repeats. The race is older than this work; PLAN has a ticket.
- Several full runs at once (load above 30 on 4 cores) make timing tests fail. Run the suites alone before you trust a failure. These failed only under load, in this session or a subagent's: `health_checks_time_out_and_honor_the_start_period`, `health_checks_probe_the_workload_and_report_status`, `foreground_tty_run_rm_removes_the_container_after_a_detached_exit`, `idle_udp_flows_are_closed`, `compose_waits_through_automatic_restarts_of_a_dependency`, and HTTP timeouts in `local_registry`. Load is the likely cause, not a proven one.
- `serve_forward_idle_timeout_exits` (buildkit) failed once with "Text file busy" and passed 60 of 60 repeats. A parallel test forked while the stand-in program was still open for writing; it is a test race.
- `ps`, `images`, `rmi` and `compose config` were compared with Docker CLI 29.10.2 and Compose v5.8.1. The remaining differences are in the deviation register.
- **Real youki:** it can't run on this host (cgroup v1), but it runs in the VM image under QEMU, which `apt-get install qemu-system-x86 qemu-system-arm` adds. The guest self-test ran there. The branch's other new features have not run against it.
- **On GitHub:** desktop and lint passed on #65 (at `8626169`; only notes changed after it), and so did the VM image release and an npm dry run. The upstream check, the new release notes and the new run summaries have not run. CI has not run on #98.

## Next steps

1. Look at the README tabs of the 14 packages on npmjs.com (the user). They fill in some time after the approval.
2. Get #98 merged. CI runs only with the `run-ci` label, and the user starts it. The user has also declined a watch on the pull request. After the merge, a VM image rehearsal (without `publish`) shows its new summary in about 8 minutes, and an npm dry run with that run ID shows the other. The link to the draft shows only at the next real release.
3. Run the user acceptance test on a Mac and on Windows with WSL2 (the user). The user already test-ran Bocker and its platform packages on Devin cloud machines (macOS, Windows, Linux), and they ran fine. Cover what no record shows as tested: Docker tools under WSL, the Windows console (`-it`, Ctrl+C, resizing), and Windows on Arm. When the user says that it passed, mark the PLAN ticket `[x]`.
4. Run `Bocker upstream check` once by hand without `issue`, and read its summary (the user).
5. Call out the behaviour changes of 0.32.0: `rmi` refusals and exit status 1, the order and exit status of `ps`, `$` in Compose files, and unset `environment` names. The package changelog lists them.
6. Look at youki 0.9.0 around 21 January 2027, and at RootlessKit 3.x (PLAN has both).
7. After a first run of the upstream check, lock the actions of the workflows with `gh actions-lock` (PLAN). The user runs the tool. GitHub shows "No lockfile was found" until then; that is only a suggestion.
8. For a later release, update Rust, `uv.lock` or a bundled program before the VM image run, not between that run and the npm publish.
9. Next gaps by value: attached `compose up`, `compose run` and `exec`; Docker's `inspect` layout; the event log slices 2 and 3; layer caching for `bocker build`.

## CI and other open work

- **What CI runs on Linux, once asked:** all npm package tests, the Python tests, every Rust suite and the registry dashboard check.
- **Known leak in a test:** `detach_keys_end_attach_without_a_terminal` (engine_api) leaves its container and monitor running. It is harmless in CI; PLAN has a ticket.
- **Deviation register:** entries for `ps`, `inspect`, `rmi` and Compose were checked against the code and Docker CLI 29.10.2 in this session. Most others were not.
- Desktop and lint are manually gated. Successful `run-ci` label runs can save caches for the same PR. Authorized `/run-ci` comments restore only. A manual run on `master` can seed caches for other PRs. [CI measurements](../../meta/notes/ci/CI_SPEEDUP.md)
- The desktop workflow tests the Linux client and engine, and uploads macOS and Windows packages. The npm workflow builds both full Linux packages in `npm-linux`.
- **cargo-deny ignores** in `deny.toml`: `chrono`, `rustls-pemfile` (via `tiny_http_dh`) and `unsafe-libyaml` (via `serde_yaml_ng`) are unmaintained with no upgrade; the user hasn't decided whether to replace them.
- **Ask first:** Engine API E6 (TLS); event log slices 2 and 3; BuildKit for `bocker build`.
- **User to-dos:** run the arm64 build on arm64 hardware; phase 4 checks on a Mac, as part of the UAT (install the darwin package with the main tarball; vfkit flags, virtiofs, graceful `machine stop`, `-p` ports reaching the Mac); phase 5 checks on Windows with WSL2, also part of the UAT (the console: `-it` raw input, Ctrl+C, resizing); check rootless BuildKit with youki on a real cgroup v2 Linux host with `bocker buildkit start`; run `bocker system service --install` on a host with a user systemd instance and check that the first `docker version` starts Bocker and the first `docker build` starts BuildKit.
- **Cloud environment threads:** ECR Public rate-limited the test pulls, so its layer CDN host isn't allowed yet; `registry.k8s.io` and MCR pick regional hosts, so a session from another region may need one more host (add it to the environment and the YAML together).
