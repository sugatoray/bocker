# Speeding up Bocker's CI

## Measured results after recommendations 1, 2 and 4

Both workflows passed on [PR #34](https://github.com/sugatoray/bocker/pull/34) on 2026-12-26 (Eastern time). **Time to finish both checks fell by 4m 13s (38%)** with prebuilt tools, parallel Windows builds and both Mac packages built on Apple Silicon. This compares one successful run per revision. The workflows overlap, so the longer workflow determines elapsed time. [Desktop run](https://github.com/sugatoray/bocker/actions/runs/52027817811) · [Lint run](https://github.com/sugatoray/bocker/actions/runs/52027817853)

| Metric | PR #32 | PR #34 |
|---|---:|---:|
| Elapsed time for both workflows | 11m 03s | 6m 50s |
| Linux lint job | 9m 35s | 4m 16s |
| ↳ `make tools` step | 4m 24s | 1s |
| Intel Mac package | 7m 27s | 2m 19s |
| Apple Silicon package | 1m 39s | 1m 39s |
| Total macOS job time including Clippy | 9m 37s | 4m 28s |

The macOS total sums job durations before billing adjustments. The Intel package installed and ran under Rosetta. CI compiled the Intel unit tests and ran the Apple Silicon tests natively.

**Windows determined the finish time.** The x64 and Arm64 cross-builds ran in parallel for 2m 59s and 3m 05s respectively. Windows waited for both, then spent 3m 27s testing, including 2m 43s on unit tests. The Arm64 job finished six seconds after x64 even though the Windows install test uses only the x64 tarballs.

## Original baseline on PR #32

The numbers come from the two runs that the `run-ci` label started on [PR #32](https://github.com/sugatoray/bocker/pull/32) on 2026-12-26: `Bocker desktop` [run 52019594134](https://github.com/sugatoray/bocker/actions/runs/52019594134) and `Bocker lint` [run 52019594237](https://github.com/sugatoray/bocker/actions/runs/52019594237). Both ran at the same time, so the label's result took the longer of the two, **11 min 3 s**. The repository's Actions cache held 0 bytes, so every job started cold.

| Job (runner) | Total | Largest steps |
|---|---|---|
| Desktop: Linux (`ubuntu-24.04`) | 8 min 28 s | Windows x64 build and pack 2:53, Windows on Arm build and pack 2:05, machine suite 1:15, toolchain + zig + `cargo install cargo-zigbuild` 1:07, unit tests 0:46 |
| Desktop: Windows (`windows-latest`) | 2 min 16 s, **after** Linux | unit tests 1:40 |
| Desktop: macOS darwin-x64 (`macos-15-intel`) | 7 min 27 s | build with vfkit 3:57, unit tests 2:05, npm tests 0:33 |
| Desktop: macOS darwin-arm64 (`macos-15`) | 1 min 39 s | build with vfkit 0:48, unit tests 0:22 |
| Lint: Linux (`ubuntu-24.04`) | 9 min 35 s | `make tools` 4:24 (compiles cargo-deny), `make clippy-cross` 2:08, `make lint` 1:39, toolchain + zig + cargo-zigbuild 1:17 |
| Lint: Clippy (`macos-latest`) | 31 s | clippy 0:20 |

### What the original numbers showed

1. **The critical path is Linux, then Windows: 10 min 44 s.** The Windows job waits for the whole Linux job, but it only needs the `bocker-win32-x64` tarball, which is ready after 6 min 18 s. The Windows on Arm build (2:05) and the upload after it sit on the path for nothing.
2. **The lint workflow mostly compiles tools, not Bocker.** `make tools` compiles cargo-deny 0.18.9 from source (4:24), and both workflows compile cargo-zigbuild with `cargo install` (about 1 minute each). That is 6.5 minutes per label, and none of it checks Bocker's code.
3. **The baseline had no Actions cache.** Compiling dependencies repeatedly across jobs, profiles and targets made caching worth testing.
4. **PR caches have limited scope.** A cache saved on a pull request's merge ref is private to that PR. A cache saved on its base branch or the default branch can serve multiple PRs. [GitHub cache scope](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching#restrictions-for-accessing-a-cache)
5. **The two workflows repeat work.** Both install the toolchain, zig and cargo-zigbuild. `make clippy-cross` in lint compiles the Windows targets that the desktop Linux job then compiles again in release.

## Recommendations

The savings are estimates from the step times above, not measurements. "Wall" means time until the label's result.

| # | Change | Estimated saving | Effort | Risk |
|---|---|---|---|---|
| 1 | Install prebuilt cargo-deny and cargo-zigbuild | Lint about 5 min; desktop about 1 min | Small | Low |
| 2 | Split the Windows cross builds into their own jobs | Desktop wall about 4 min | Small | Low |
| 3 | Cache Cargo with `Swatinem/rust-cache`, warmed by runs on the base branch | Most dependency compiling on warm runs (unmeasured) | Medium | Medium: cache size, and the cost of manual runs |
| 4 | Build the Intel Mac package (darwin-x64) on the Apple Silicon runner | macOS x64 from 7.5 min to about 2 min | Medium | Medium: needs a check that the Intel binary runs there under Rosetta |
| 5 | Remove the duplicated work between the workflows | 1–2 min of runner time | Medium | Low |
| 6 | Smaller tweaks: no debug info in test builds, pinned toolchain, skip unaffected jobs | Seconds to a minute each | Small | Low |

**Status (2026-12-26)** — Recommendations 1, 2 and 4 passed CI on PR #34. Recommendation 3 supports same-PR reuse and manual base-branch warming. Savings still need measurement. Recommendations 5 and 6 remain undecided.

### 1. Install prebuilt tools instead of compiling them

- **cargo-deny:** [`taiki-e/install-action`](https://github.com/taiki-e/install-action) installs cargo-deny from its GitHub release binaries, with checksums, in seconds: `uses: taiki-e/install-action@v2` with `tool: cargo-deny@0.18.9`. To keep `make tools` the one way to install the tools locally and in CI, the Makefile can instead download the release tarball for `CARGO_DENY_VERSION` and check its SHA-256 (cargo-deny publishes `x86_64-unknown-linux-musl` and macOS archives on [its releases](https://github.com/EmbarkStudios/cargo-deny/releases)). This also removes the yanked-crate warning about `pin-project-lite 0.2.16`, which comes from compiling cargo-deny with its own `Cargo.lock`.
- **cargo-zigbuild:** `pip install cargo-zigbuild` installs a prebuilt wheel (0.25.1 on [PyPI](https://pypi.org/project/cargo-zigbuild/) for Linux x86-64 and arm64 and for macOS) and pulls in `ziglang` as a dependency, replacing both `pip install ziglang` and `cargo install --locked cargo-zigbuild` ([cargo-zigbuild README](https://github.com/rust-cross/cargo-zigbuild#installation)). `taiki-e/install-action` supports it too.
- **Where:** `bocker-desktop.yml`, `bocker-lint.yml`, and the same install step in `bocker-guest-release.yml` and `bocker-npm-publish.yml`.

### 2. Take the Windows builds off the critical path

Split the Linux job into three that run in parallel:

```text
gate ─┬─ linux-tests      (unit tests, machine suite, npm tests)
      ├─ win32-x64 build  ──► windows (unit tests, installed package)
      ├─ win32-arm64 build
      └─ macos (matrix)
```

`windows` then needs only `win32-x64` (`needs: [gate, win32-x64]`), so it starts after about 4 minutes (setup plus the 2:53 build) instead of 8.5. `remove-label` lists all the jobs in `needs`. Each split job installs the toolchain again (about 1 minute today, a few seconds after recommendation 1) and uses another runner, but runners in parallel cost minutes, not wall time.

### 3. Cache Cargo, and give the cache a base branch

**Reuse within one PR.** Add `run-ci` to run the checks. On a cache miss, each successful job saves dependencies under `refs/pull/<number>/merge`. After pushing another commit, add the label again. Compatible entries can be reused across commits on that PR without a separate warm-up. Other PRs cannot read these entries, which count toward the repository storage limit.

**Optional warming across PRs.** In **Actions**, select **Bocker desktop** or **Bocker lint**, choose **Run workflow**, and select the base branch. Use `master` for repository-wide reuse or `feat/add_bocker` for PRs targeting that branch. GitHub requires the workflow on the default branch before manual dispatch is available. The selected branch must also contain the caching steps. [Manual dispatch requirements](https://docs.github.com/en/actions/managing-workflow-runs-and-deployments/managing-workflow-runs/manually-running-a-workflow)

Each dispatch runs the selected workflow in full and warms only its own jobs. To warm both, dispatch each once. Skip a dedicated warm-up if the next few runs are unlikely to recover its cost. Pushes, merges and schedules trigger no maintenance runs.

| Run | Restore matching caches | Save after a successful job |
|---|---|---|
| Manual dispatch on the default branch or `feat/add_bocker` | Yes | Yes, when the key needs updating |
| Manual dispatch on another branch or tag | Yes | No |
| `run-ci` label | Yes | Yes, within that PR when the key needs updating |
| Authorized `/run-ci` comment | Yes | No |

The event check matters because comment runs use the default branch ref while checking out PR code. A miss falls back to a normal build.

[`Swatinem/rust-cache` v2.9.3](https://github.com/Swatinem/rust-cache/tree/v2.9.3) caches Cargo registry and Git dependencies plus dependency builds under `src/packages/bocker/target`, including the nested `target/client`. Cargo-installed tools are excluded. Six desktop and two lint entries have distinct keys, including the matrix platform where applicable. Both Mac targets run on the same host architecture, so the platform matters. The action also accounts for runner OS and architecture, Rust version, environment, manifests and lockfiles. A compatible partial hit can still require recompilation.

**Measure the cost before automating.** Check the cache step and post-job logs for restored and saved keys, then check **Actions → Caches** for branch, size and last access. Compare the following PR runs against similar cold jobs, including restore overhead.

1. For a few weeks, note for each manual warm-up run: its runner minutes, and the minutes saved by the pull-request runs that used the cache (PR #34 job times above minus comparable warm job times). The run's job durations are on its Actions page or from the `gh api` command under "Measuring a change"; multiply by the per-minute rates in [runner pricing](https://docs.github.com/en/billing/reference/actions-runner-pricing), or read the totals under **Settings → Billing → Usage**. The older `actions/runs/<id>/timing` endpoint returned 0 billable minutes for the 2026-12-26 runs, so don't rely on it.
2. Compare with what the other triggers would cost: a `push` trigger costs one warm-up per merge, and a weekly `schedule` costs about four a month. Pick the cheapest one that keeps caches younger than 7 days in the weeks you work on Bocker, or stay manual.

The repository's default cache limit is 10 GB, and caches unused for 7 days are evicted ([GitHub docs](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching#usage-limits-and-eviction-policy)). With eight cache entries per full set, the limit can fill up, so measure the sizes after the first warm run and drop the release targets from the cache if needed. [sccache](https://github.com/mozilla/sccache) with its GitHub Actions backend is an alternative that caches per compilation unit, with more setup.

### 4. Build darwin-x64 on Apple Silicon

The desktop matrix now builds both packages in separate jobs on `macos-15`. The Intel job targets `x86_64-apple-darwin` with the macOS SDK. The npm publish workflow still uses `macos-15-intel` for the Intel package.

| Concern | Finding |
|---|---|
| Compiling for Intel on Apple Silicon | `scripts/build-desktop.sh darwin-x64` already passes `--target x86_64-apple-darwin`, so only `rustup target add x86_64-apple-darwin` is new. `build.rs` only reads the target OS. The C code in dependencies (`ring`, `aws-lc-sys`, through the `cc` crate) is compiled by Apple's clang, which builds for both architectures with the same SDK. |
| vfkit | Resolved. Both packages bundle the same universal vfkit binary (see `scripts/vfkit.pins`), so `codesign --verify` and `vfkit --version` behave the same on either runner. |
| Rosetta on the runner | Installed: [runner-images#15575](https://github.com/actions/runner-images/issues/15575) runs x86_64 binaries under Rosetta on `macos-15` and `macos-26`. The same issue reports a floating-point comparison that gives wrong results under Rosetta on hosted runners, though not on a physical M1. |
| Intel unit tests | Don't run them under Rosetta, because of that issue. The darwin-arm64 job runs the same unit tests natively; `cargo test --no-run --target x86_64-apple-darwin` still checks that they compile for Intel. |
| Install test | npm refuses to install `@bocker/darwin-x64` (`"cpu": ["x64"]`) with an arm64 Node, and `bin/bocker.cjs` picks its package from `process.arch`. Use an Intel Node under Rosetta: `actions/setup-node` with `architecture: x64`. Then `bocker --version`, `--help` and `machine status` run as they do on the Intel runner. |

### 5. Stop doing the same work twice

- **Lint as jobs:** run the lint checks as jobs inside `Bocker desktop`, or share a cache key between the workflows, so `make clippy-cross` and the Windows cross builds reuse the same compiled dependencies.
- **Clippy and the build:** `make clippy` on Linux checks the full and client builds with `--all-targets`, which also compiles the test dependencies that the desktop Linux job compiles again for `cargo test`. With a shared cache this costs only the Bocker crate itself.

### 6. Smaller tweaks

- **Debug info:** set `CARGO_PROFILE_DEV_DEBUG=0` and `CARGO_PROFILE_TEST_DEBUG=0` in CI. They make links faster and caches smaller; CI never runs a debugger. `rust-cache` already sets `CARGO_INCREMENTAL=0`.
- **Pinned toolchain:** in the measured runs, `rustup toolchain install stable` replaced the runner image's 1.100.1 with 1.101.0 before anything else ran. A `rust-toolchain.toml` pinning the toolchain keeps cache keys stable between runs (`stable` moves every six weeks and invalidates every cache) and skips that download whenever the image already has the pinned version. It's also more reproducible, but it takes away the automatic move to each new Rust release.
- **Skip unaffected jobs:** the `gate` job could look at the files the pull request changes (for example with [`dorny/paths-filter`](https://github.com/dorny/paths-filter)) and skip the Rust jobs for a docs-only pull request. Path filters on the triggers themselves were removed when the label gate came in, so this would bring them back inside the gate.
- **Licence downloads:** every desktop build runs `scripts/licenses.py`, which downloads licence texts into `~/.cache/bocker-licenses` (or `BOCKER_LICENSES_CACHE_PATH`). Caching that folder with `actions/cache`, keyed on `Cargo.lock`, saves the downloads and also avoids the HTTP 503 failures from `raw.githubusercontent.com` that failed a run on [PR #24](https://github.com/sugatoray/bocker/pull/24).
- **Linker:** no change needed. Rust uses `lld` by default on `x86_64-unknown-linux-gnu` since 1.90, and CI ran 1.101.0. `mold` would gain little on top.

## Not recommended for now

- **Larger runners:** they are billed per minute and, for a personal account, may not be available at all ([larger runners](https://docs.github.com/en/actions/concepts/runners/larger-runners)). Recommendations 1–3 cost nothing.
- **Debug builds for the packaged binaries:** the install tests check the release binaries that ship, so they should stay release builds with LTO.
- **Dropping `--locked`:** it would make builds less reproducible and save no time.

## Measuring a change

1. For same-PR reuse, compare a cold label run with the next label run on that PR. For base-branch reuse, warm the base and check a fresh PR without its own cache. Confirm cache hits in the logs.
2. Compare the step times with the table above. To list them for a run: `gh api repos/sugatoray/bocker/actions/runs/<run-id>/jobs -q '.jobs[] | .name, (.steps[] | "  \(.name): \(.started_at) -> \(.completed_at)")'`
3. Check the cache size under **Actions → Caches** or with `gh api repos/sugatoray/bocker/actions/cache/usage`.
4. Update the baseline table here once a change lands.
