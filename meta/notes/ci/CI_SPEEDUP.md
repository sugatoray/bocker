# Speeding up Bocker's CI

Where the time goes in the `Bocker desktop` and `Bocker lint` workflows, and what would cut it, ranked by payoff. Nothing here has been applied; each change is a proposal to try on its own branch and measure.

## Measured baseline

The numbers come from the two runs that the `run-ci` label started on [PR #32](https://github.com/sugatoray/bocker/pull/32) on 2026-12-26: `Bocker desktop` [run 52019594134](https://github.com/sugatoray/bocker/actions/runs/52019594134) and `Bocker lint` [run 52019594237](https://github.com/sugatoray/bocker/actions/runs/52019594237). Both ran at the same time, so the label's result took the longer of the two, **11 min 3 s**. The repository's Actions cache held 0 bytes, so every job started cold.

| Job (runner) | Total | Largest steps |
|---|---|---|
| Desktop: Linux (`ubuntu-24.04`) | 8 min 28 s | Windows x64 build and pack 2:53, Windows on Arm build and pack 2:05, machine suite 1:15, toolchain + zig + `cargo install cargo-zigbuild` 1:07, unit tests 0:46 |
| Desktop: Windows (`windows-latest`) | 2 min 16 s, **after** Linux | unit tests 1:40 |
| Desktop: macOS darwin-x64 (`macos-15-intel`) | 7 min 27 s | build with vfkit 3:57, unit tests 2:05, npm tests 0:33 |
| Desktop: macOS darwin-arm64 (`macos-15`) | 1 min 39 s | build with vfkit 0:48, unit tests 0:22 |
| Lint: Linux (`ubuntu-24.04`) | 9 min 35 s | `make tools` 4:24 (compiles cargo-deny), `make clippy-cross` 2:08, `make lint` 1:39, toolchain + zig + cargo-zigbuild 1:17 |
| Lint: Clippy (`macos-latest`) | 31 s | clippy 0:20 |

### What the numbers show

1. **The critical path is Linux, then Windows: 10 min 44 s.** The Windows job waits for the whole Linux job, but it only needs the `bocker-win32-x64` tarball, which is ready after 6 min 18 s. The Windows on Arm build (2:05) and the upload after it sit on the path for nothing.
2. **The lint workflow mostly compiles tools, not Bocker.** `make tools` compiles cargo-deny 0.18.9 from source (4:24), and both workflows compile cargo-zigbuild with `cargo install` (about 1 minute each). That is 6.5 minutes per label, and none of it checks Bocker's code.
3. **Nothing is cached.** Every job compiles Bocker's 200 locked crates from scratch, in up to four configurations (debug, test, client, release) and four targets. The Intel Mac is the slowest machine, at 2:05 for unit tests against 0:22 on Apple Silicon.
4. **Caches couldn't help with the current triggers anyway.** A run can restore caches from its own branch, the default branch and, for a pull request, the base branch ([GitHub docs](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching#restrictions-for-accessing-a-cache)). CI only runs on labelled pull requests, never on `master` or `feat/add_bocker`, so no base-branch cache ever exists. Each new pull request would start cold, and only re-runs on the same pull request would hit.
5. **The two workflows repeat work.** Both install the toolchain, zig and cargo-zigbuild. `make clippy-cross` in lint compiles the Windows targets that the desktop Linux job then compiles again in release.

## Recommendations

The savings are estimates from the step times above, not measurements. "Wall" means time until the label's result.

| # | Change | Estimated saving | Effort | Risk |
|---|---|---|---|---|
| 1 | Install prebuilt cargo-deny and cargo-zigbuild | Lint about 5 min; desktop about 1 min | Small | Low |
| 2 | Split the Windows cross builds into their own jobs | Desktop wall about 4 min | Small | Low |
| 3 | Cache Cargo with `Swatinem/rust-cache`, warmed from the base branch | Most dependency compiling on warm runs (unmeasured) | Medium | Medium: cache size, a new trigger |
| 4 | Build darwin-x64 on the Apple Silicon runner | macOS x64 from 7.5 min to about 2 min | Medium | Medium: needs a check that the x64 binary runs there |
| 5 | Remove the duplicated work between the workflows | 1–2 min of runner time | Medium | Low |
| 6 | Smaller tweaks: no debug info in test builds, pinned toolchain, skip unaffected jobs | Seconds to a minute each | Small | Low |

With 1 and 2 alone, the label's result should take about 7 minutes instead of 11, limited by the Intel Mac. Adding 4 would bring it to about 6 minutes, and 3 should cut most of what's left on runs after the first.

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

[`Swatinem/rust-cache`](https://github.com/Swatinem/rust-cache) caches `~/.cargo` and `target/`, keyed on `Cargo.lock`, the toolchain and the job. It removes the workspace's own crates before saving, so warm runs recompile only Bocker. It also empties `~/.cargo/bin` before saving, so it doesn't replace recommendation 1. Set `workspaces: src/packages/bocker -> target`. The client build (`target/client`) also needs caching, so either list it as well or give `cache-directories` its path.

Caches need a base-branch run to share across pull requests (finding 4). Two options that keep the label gate for pull requests:

- **A `push` trigger on `master` (and `feat/add_bocker` while it lives):** a merge would run the jobs once and save the caches, with `save-if: ${{ github.event_name == 'push' }}` so pull-request runs only restore. This changes the rule that only a label starts CI, so it's your call.
- **A weekly `schedule` or a manual Run workflow on `master`:** fewer runs, but caches expire after 7 days unused.

The repository's default cache limit is 10 GB, and caches unused for 7 days are evicted ([GitHub docs](https://docs.github.com/en/actions/reference/workflows-and-actions/dependency-caching#usage-limits-and-eviction-policy)). With about six jobs, each holding debug, client and release targets, the limit can fill up, so measure the sizes after the first warm run and drop the release targets from the cache if needed. [sccache](https://github.com/mozilla/sccache) with its GitHub Actions backend is an alternative that caches per compilation unit, with more setup.

### 4. Build darwin-x64 on Apple Silicon

`macos-15-intel` takes 7.5 minutes against 1.5 on `macos-15`. `x86_64-apple-darwin` is a normal `rustup target add` on an Apple Silicon Mac with the same SDK, so the arm64 runner can build both packages. Before switching, check two things: whether the x64 `bocker` binary runs there under Rosetta for the install test, and whether the downloaded x64 vfkit passes `codesign --verify`. If it doesn't run, keep the Intel runner only for the install test and build there with the cache from recommendation 3. GitHub has been retiring its Intel macOS images, so this job will need a new home eventually anyway ([runner images](https://github.com/actions/runner-images)).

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

1. Apply one recommendation on a branch, add the `run-ci` label, then add it again once the first run finishes, so you get a cold and a warm run.
2. Compare the step times with the table above. To list them for a run: `gh api repos/sugatoray/bocker/actions/runs/<run-id>/jobs -q '.jobs[] | .name, (.steps[] | "  \(.name): \(.started_at) -> \(.completed_at)")'`
3. Check the cache size under **Actions → Caches** or with `gh api repos/sugatoray/bocker/actions/cache/usage`.
4. Update the baseline table here once a change lands.
