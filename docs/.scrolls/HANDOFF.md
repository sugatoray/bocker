# HANDOFF.md — Change of Guard

## Current state

Bocker 0.31.0 is out: the [GitHub release](https://github.com/sugatoray/bocker/releases/tag/bocker-v0.31.0) and all 14 npm packages, with provenance (checked in the registry). The user reports that every workflow passed, and that the README tabs on npmjs.com show correctly. [#44](https://github.com/sugatoray/bocker/pull/44) and [#53](https://github.com/sugatoray/bocker/pull/53) are merged, and their parent issues are closed.

Branch `claude/gallant-euler-qfpi6h` holds the next work, on top of the 0.31.0 commit. [#65](https://github.com/sugatoray/bocker/pull/65) is its open pull request, and its version is still 0.31.0. The user asked for the five or six most important gaps, in order of priority:

1. **`rmi` protects images in use**, with `--force`.
2. **Compose variables:** `.env`, `--env-file`, `env_file` and the `COMPOSE_*` variables.
3. **Compose `depends_on` conditions.**
4. **`ps --filter`, `--format`, `-n`, `-l`, `-s`, `inspect --format`, and image digests.** `GET /containers/json` honours `limit`.
5. **Compose profiles.** `x-` fields and YAML merge keys (`<<`) followed on the user's request.
6. **Cgroup v1 hosts** get an explanation.

Later in the session, also at the user's request:

- **CI** runs all npm package tests (below).
- **Feature dashboard:** four statuses, set by the marks in `PLAN.md`. "Bocker on macOS and Windows" is UAT pending. Four partly built tickets are WIP (named networks, the Engine API server, the Engine API through the VM, and the deviation check). The assistant chose those four; the user has not confirmed them.
- **uv and pytest:** a root `pyproject.toml` and `uv.lock` hold the Python tools, the eight Python test files use pytest, and the four workflows that ran `pip install cargo-zigbuild` use uv. CI runs `make test-python`. The workflow changes have not run on GitHub yet; locally, the locked cargo-zigbuild and Zig built the Windows client.
- **Engine suites in CI:** `Bocker desktop` has a job that runs every Rust suite (`make test-rust`) and the registry dashboard browser check (`make test-dashboard`). It has not run on GitHub yet. Its first run can show flaky tests, or problems with the runner's Docker CLI or cgroup v2, which this host lacks.
- **0.31.0 release:** the feature list, plan and limits now describe it.

Three fixes came up on the way: an attached container could lose its result with "Broken pipe", `rm` could fail with "Directory not empty", and the lifecycle tests left processes running. `SCROLLS.md` now has a rule for the notes of parallel subagents, which the user asked for. Three subagents (images, containers, Compose) did much of this work. Their notes and reports are merged into these scrolls, so nothing in `.trash/` is needed.

## Verification

- In the last full run, after the Compose merge-key change, 15 of 17 Rust suites passed as a normal user. The other two had one failure each, both explained below (`manifest_declares…` and `serve_forward…`). No Rust code changed after it. Clippy, with and without the engine, the client's unit tests, the 118 package tests and the skill and `tests/scripts/` suites pass too.
- `manifest_declares_the_minimum_rust_version_of_locked_dependencies` needs `cargo` on the test user's `PATH`. It fails in the split run, and passes as root.
- `events_record_container_controls` failed once in a full run (`stop` logged before `die`) and passed 60 of 60 repeats. The race is older than this work; PLAN has a ticket.
- Several full runs at once (load above 30 on 4 cores) make timing tests fail. Run the suites alone before you trust a failure. These failed only under load, in this session or a subagent's: `health_checks_time_out_and_honor_the_start_period`, `health_checks_probe_the_workload_and_report_status`, `foreground_tty_run_rm_removes_the_container_after_a_detached_exit`, `idle_udp_flows_are_closed`, `compose_waits_through_automatic_restarts_of_a_dependency`, and HTTP timeouts in `local_registry`. Load is the likely cause, not a proven one.
- `serve_forward_idle_timeout_exits` (buildkit) failed once with "Text file busy" and passed 60 of 60 repeats. A parallel test forked while the stand-in program was still open for writing; it is a test race.
- `ps`, `images`, `rmi` and `compose config` were compared with Docker CLI 29.10.2 and Compose v5.8.1. The remaining differences are in the deviation register.
- **Not checked:** nothing ran against the real youki, because this host has cgroup v1. CI has not run on the branch.

## Next steps

1. Get #65 reviewed and merged. CI runs only with the `run-ci` label, which needs the user's approval.
2. Run the user acceptance test on a Mac and on Windows with WSL2 (the user). The user already test-ran Bocker and its platform packages on Devin cloud machines (macOS, Windows, Linux), and they ran fine. Cover what no record shows as tested: Docker tools under WSL, the Windows console (`-it`, Ctrl+C, resizing), and Windows on Arm. When the user says that it passed, mark the PLAN ticket `[x]`.
3. Call out the behaviour changes at release: `rmi` refusals and exit status 1, the order and exit status of `ps`, `$` in Compose files, and unset `environment` names. The package changelog lists them.
4. Next gaps by value: attached `compose up`, `compose run` and `exec`; Docker's `inspect` layout; the event log slices 2 and 3; layer caching for `bocker build`.

## CI and other open work

- **CI runs every package test, but has not done so yet.** The Linux job of `bocker-desktop.yml` now runs `npm ci` and `npm test`. The commands passed in a clean clone, and failed there with a stale keyword list and a changed banner template. The first run on GitHub needs the `run-ci` label.
- **Deviation register:** entries for `ps`, `inspect`, `rmi` and Compose were checked against the code and Docker CLI 29.10.2 in this session. Most others were not.
- Desktop and lint are manually gated. Successful `run-ci` label runs can save caches for the same PR. Authorized `/run-ci` comments restore only. A manual run on `master` can seed caches for other PRs. [CI measurements](../../meta/notes/ci/CI_SPEEDUP.md)
- The desktop workflow tests the Linux client and uploads macOS and Windows packages. The npm workflow builds both full Linux packages in `npm-linux`.
- **cargo-deny ignores** in `deny.toml`: `chrono`, `rustls-pemfile` (via `tiny_http_dh`) and `unsafe-libyaml` (via `serde_yaml_ng`) are unmaintained with no upgrade; the user hasn't decided whether to replace them.
- **Ask first:** Engine API E6 (TLS); event log slices 2 and 3; BuildKit for `bocker build`.
- **User to-dos:** run the arm64 build on arm64 hardware; phase 4 checks on a Mac, as part of the UAT (install the darwin package with the main tarball; vfkit flags, virtiofs, graceful `machine stop`, `-p` ports reaching the Mac); phase 5 checks on Windows with WSL2, also part of the UAT (the console: `-it` raw input, Ctrl+C, resizing); check rootless BuildKit with youki on a real cgroup v2 Linux host with `bocker buildkit start`; run `bocker system service --install` on a host with a user systemd instance and check that the first `docker version` starts Bocker and the first `docker build` starts BuildKit.
- **Cloud environment threads:** ECR Public rate-limited the test pulls, so its layer CDN host isn't allowed yet; `registry.k8s.io` and MCR pick regional hosts, so a session from another region may need one more host (add it to the environment and the YAML together).
