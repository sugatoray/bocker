# Bocker maintainer guide

This guide tells maintainers how the repository is organized, how to test a change, and how to build the packages. To publish them, read [`PUBLISH.md`](PUBLISH.md).

Write the guides in `meta/` in simple language, with lists in place of long paragraphs. [`/simple-docs`](../skills/maint/simple-docs/SKILL.md) has the rules and a check.

## Layout

| Path | What it holds |
| --- | --- |
| [`src/packages/bocker/`](../src/packages/bocker/) | The Rust CLI, the npm wrapper for `@sugatoray-ai/bocker`, and the native build scripts |
| [`src/platform-packages/`](../src/platform-packages/) | The thirteen [companion packages](#companion-packages) |
| [`pyproject.toml`](../pyproject.toml), [`uv.lock`](../uv.lock) | The [Python tools](#python-tools), managed by uv |
| [`tests/`](../tests/) | All tests, in folders that mirror [what they test](#test-folders) |
| [`dockerfiles/`](../dockerfiles/README.md) | Example Dockerfiles and their sample apps. No test builds them, so build and run an example after you change it. |
| [`.gitattributes`](../.gitattributes) | Keeps Linux line endings (LF) in `dockerfiles/` when Git on Windows checks the files out |
| [`scripts/`](../scripts/) | Scripts for the whole repository |
| [`.githooks/`](../.githooks/) | The [Git hook](#git-hook) that checks the formatting before each commit |
| [`skills/maint/`](../skills/maint/) | This repository's own [maintenance skills](#agent-skills) |
| [`.agents/skills/`](../.agents/skills/) | Skills for Codex, with links for Claude Code in `.claude/skills/` |
| [`notes/`](notes/) | Longer notes, such as the [cloud environment](notes/envs/cloud-environment.md) and the [command line](#docker-parity-notes) |
| [Bocker Scrolls](../docs/.scrolls/STARTER.md) | The handoff, gap notes and backlog, and how to update them |
| [`SECURITY.md`](../SECURITY.md) | How to report a vulnerability. Every npm package has a [copy](#security-policy). |
| [`.dockerignore`](../.dockerignore) | The files that a build from the top folder does not copy into the image. Add new kinds of secret files here. |
| [`CONTRIBUTING.md`](../CONTRIBUTING.md) | Where users report bugs and gaps. See [Contributing guide](#contributing-guide). |
| [Bocker changelog](../CHANGELOG.md) | User-facing changes. Record each one here. |

### Rust source

All paths in this section are in `src/packages/bocker/`.

- **`src/main.rs`** sends commands to the Bocker VM when necessary. Then it hands over to one of two command lines:
  - `src/cli.rs`: the full CLI, built with `cfg(engine)`. It has the list of commands. The options of a command, and what it does, are in `src/cli/` or beside the code that it uses. Give a command below `container` or `image` the same options type as its short form.
  - `src/client.rs`: the macOS and Windows client.
- **`build.rs`** sets `cfg(engine)` only for Linux targets with the default `engine` feature. The optional dependencies of that feature are Linux-only.
- **`src/engine_api.rs` and `src/engine_api/`** are the Docker Engine API server (`bocker system service`).
- **`src/events.rs`** is the event log of the store. It has:
  - `Store::record_event`.
  - The reader that `GET /events` and `bocker events` share.
  - The CLI command.
- **`src/system.rs` and `src/system/`** are `version`, `info`, `system df` and `system prune`. `src/system/info.rs` has the text of `info`, and is in both builds, because the browser interface shows it too.
- **`src/desktop.rs` and `src/desktop/`** are the browser interface (`bocker ui`), in both builds. The code is in `src/desktop/ui.rs` and `src/desktop/ui/`. See [Browser interface](#browser-interface). The macOS and Windows client is not here, but in `src/client.rs`.
- **`src/hub.rs` and `src/hub/`** are its Docker Hub part: the requests to Docker Hub, and the Explore section. The My registry section is here too.
- **`src/bridge/`** is the command bridge: `bocker guest-agent` and the `BOCKER_HOST` client. `mux.rs` carries many agent connections over one, for the macOS port forwarder. `http.rs` is the HTTP reader and writer that the Engine API and the browser interface share.
- **`src/local_https/`** makes the certificate of `bocker registry https`, in both builds: `certificate.rs` has the files, and `trust.rs` has the lists of trusted certificates. It runs outside the VM, and sends the guest a copy through the hidden `registry https internal-install`.
- **`src/credentials.rs` and `src/credentials/`** save registry logins in the credential store, in both builds. There is one file for each system. In the VM, a command asks over a descriptor that the guest agent gives it (`BOCKER_CREDENTIALS_FD`). The agent passes the question to the client as a `Credentials` frame, and the client answers from the store of its computer.
- **`src/cli.json`** is the grammar of the full CLI. The client uses it to rewrite paths. After you change an option or command:
  1. Run `BOCKER_WRITE_CLI_SCHEMA=1 cargo test --locked --bin bocker the_committed_cli_schema_is_current`.
  2. Commit the file. The test fails while the file is stale.
  3. Record the help of the [CLI tour](#cli-tour) again. `npm test` fails while it lacks the change.

Each top-level `.rs` file in `src/packages/bocker/src/` is an entry point, or the parent of a folder with the same name. For example, `image.rs` is the parent of `image/`.

- Put a new helper in the folder of its parent.
- The `top_level_modules_keep_their_helpers_in_folders` unit test in `main.rs` lists the permitted top-level names.

### Build scripts and VM image

All paths in this section are in `src/packages/bocker/`.

| File | What it does |
| --- | --- |
| `bin/platform.cjs` | Selects the native package for a machine |
| `scripts/fetch-buildkit.sh` | Gets the BuildKit and RootlessKit releases pinned in `scripts/buildkit.pins`, and puts them in the ignored `native/buildkit-linux-<arch>/` |
| `scripts/stage-buildkit-package.cjs` | Copies those releases into the optional `@bocker/buildkit` packages in `src/platform-packages/bocker-buildkit*/` |
| `scripts/stage-platform-package.cjs` | Copies the binaries of each platform into its package in `src/platform-packages/` |
| `scripts/build-desktop.sh` | Builds the macOS and Windows clients into `native/<platform>/` |
| `scripts/fetch-vfkit.sh` | Adds the vfkit release pinned in `scripts/vfkit.pins` to the macOS clients |
| `scripts/check-help.cjs` | Checks that the help of an installed desktop client lists every command in `src/cli.json`. The desktop workflow runs it. |
| `scripts/build-guest.sh` | Builds the VM image into the ignored `dist/guest/` |

`guest/` holds the files and Alpine package locks for the VM image that macOS and Windows run in a VM. [`docs/design/desktop-platforms.md`](../docs/design/desktop-platforms.md) has the design for macOS and Windows.

### Main package metadata

[`src/packages/bocker/package.json`](../src/packages/bocker/package.json) names its author and links in the same way as [`@sugatoray-ai/aiskills`](https://github.com/sugatoray/aiskills/blob/master/src/packages/aiskills/package.json):

- `"author": "Sugato Ray (https://github.com/sugatoray)"`.
- `homepage` points to this repository.
- `bugs` points to its [Discussions](https://github.com/sugatoray/bocker/discussions), because only collaborators can open issues.
- `repository` is a git URL with the `directory` of the package.

Keep these fields after `description` and `keywords`.

### Companion packages

[`src/platform-packages/`](../src/platform-packages/) holds thirteen packages:

- Six `bocker-<platform>` folders with native binaries.
- Four `bocker-vm-<platform>` folders with VM images.
- Three folders for BuildKit: `bocker-buildkit` and its Linux binaries.

**What you edit by hand:** descriptions, READMEs and [changelogs](#changelogs-of-the-companion-packages). Manage [npm keywords](#npm-keywords) in one central file.

**What staging copies in:** binaries, licences and `THIRD_PARTY.md`. The `.gitignore` in `src/platform-packages/` keeps these out of git.

**What the sync script writes:**

- The fields that all packages share with the main package: `version`, `author`, `contributors`, `license`, `homepage`, `repository`, `bugs` and `funding`. `repository.directory` becomes the folder of the package itself.
- The BuildKit versions in the `bocker` field.
- The `optionalDependencies` of the main package.
- The copies of the root `LICENSE` and `SECURITY.md` in the main package and every companion package.

These values come from `src/packages/bocker/package.json` and `scripts/buildkit.pins`. After you change one of those files:

1. Go to the package directory, `src/packages/bocker/`.
2. Run `node scripts/sync-platform-packages.cjs`.
3. Commit the result.

**Checks:**

- The BuildKit packages keep their `Apache-2.0` licence.
- Staging refuses a folder with an incorrect `name`, `os`, `cpu`, `files` or shared field, or a changelog without an entry for the version.
- `platform_packages.cjs` runs `sync-platform-packages.cjs --check` against the repository.

### New version

1. From the package directory, run `node scripts/bump-version.cjs NEW_VERSION`. It changes:
   - `package.json`, `Cargo.toml` and `Cargo.lock`.
   - The install commands in the README.
   - The version in `docs/.scrolls/SPEC.md` and `docs/docker-cli-parity.md`.
   - The platform packages, through `sync-platform-packages.cjs`.
   - The [changelogs of the companion packages](#changelogs-of-the-companion-packages): each gets an entry for the new version.
2. Add the entries of the two Bocker changelogs by hand, check those of the companion packages, and change the version in the [acceptance test](UAT.md).
3. Rebuild the [banner](#banners), because it shows the version.
4. Record the [CLI tour](#cli-tour) again with the new build. If a command now ends with another exit status, change `exit` in `sessions.yaml` first. No test fails if you forget it, and users see the old version in `bocker ui`.

The script changes nothing if a place that it expects is missing. `tests/packages/bocker/bump_version.cjs` tests it.

### Test folders

- [`tests/packages/bocker/`](../tests/packages/bocker/) holds the tests for `src/packages/bocker/`, its `scripts/` included. The Linux runtime checks are shell scripts in the same folder.
- [`tests/scripts/`](../tests/scripts/) holds the tests for the top-level [`scripts/`](../scripts/). Each Python script has one test file with the same name and the prefix `test_`. For example, `tests/scripts/test_check_cloud_env.py` tests `scripts/check_cloud_env.py`. To run them, use `uv run pytest tests/scripts`.
- [`scripts/uat_mac.sh`](../scripts/uat_mac.sh) runs the Mac part of the [acceptance test](UAT.md). CI can't run it, because its Macs can't start the VM, so `tests/scripts/test_uat_mac.py` only checks how it judges the output of each step. Change the script, its test and the guide together.
- [`scripts/uat_mac_more.sh`](../scripts/uat_mac_more.sh) runs the steps of that test that need sleep, a restart or a day, and steps 29 and 30. It uses functions of `uat_mac.sh`, and keeps its place in `.trash/tmp/uat-more-VERSION` between runs. `tests/scripts/test_uat_mac_more.py` also checks that it goes on after each of them, with stand-ins for Bocker and macOS.
- Put nothing else at the top of `tests/`.
- Cargo finds the Rust integration tests through explicit targets in the package manifest.

### Python tools

[uv](https://docs.astral.sh/uv/) manages the Python tools of this repository. The root [`pyproject.toml`](../pyproject.toml) lists them, and [`uv.lock`](../uv.lock) pins their versions. It is not a package, in the same way as the private root [`package.json`](../package.json). Nothing builds or publishes it.

| Group | What it holds | How to use it |
| --- | --- | --- |
| `dev` (default) | pytest, and PyYAML for `scripts/check_cloud_env.py` | `uv run pytest` |
| `build` | cargo-zigbuild, and Zig with it | `uv run --group build COMMAND` |
| `browser` | Playwright for `tests/packages/bocker/registry_dashboard.py` | `uv run --group browser COMMAND` |

- `uv run` creates `.venv/` and installs what is missing. Git ignores `.venv/` and `__pycache__/`.
- `make test-python` runs all Python tests, as CI does. It fails if `uv.lock` does not match `pyproject.toml`.
- Write Python tests for pytest. Name each file `test_*.py` and each class `Test*`, or pytest does not find them.
- To add a tool, run `uv add --group GROUP NAME`. To update the versions, run `uv lock --upgrade`. Commit `uv.lock` with the change.
- The scripts in `src/packages/bocker/scripts/` use only the standard library. The build scripts start them with `python3 -I`, without uv.

### Rust version

[`rust-toolchain.toml`](../rust-toolchain.toml) pins the Rust that builds and checks Bocker. Its comments explain each key and the values that it accepts.

- **How it works:** rustup reads this file by itself in the repository. It installs what is missing when you run `cargo`. The workflows run `rustup toolchain install`, which reads the same file.
- **Where it applies:** in the folder that you run `cargo` from. `scripts/build-linux.sh` names the version explicitly, because youki has a `rust-toolchain.toml` of its own.
- **In the npm package:** there is no such file, and `build-linux.sh` uses the `stable` Rust of the packager.
- **Different from `rust-version`:** `rust-version` in `Cargo.toml` is the oldest Rust that can compile Bocker.

**To move to a new Rust:**

1. Wait for the **Bocker upstream check** to report it, or look at the [Rust releases](https://github.com/rust-lang/rust/releases).
2. Change `channel` in `rust-toolchain.toml`.
3. Run `make lint` and `make test-rust`. A new Clippy can find new problems.
4. For a release, run **Bocker VM image release** again. `Bocker npm publish` refuses a VM image run that used another Rust.

**CI integration:** many CI tools read `rust-toolchain.toml` to set up Rust. One is the GitHub Action [rust-toolchain-toml](https://github.com/marketplace/actions/rust-toolchain-toml). Bocker does not need it, because the runners of GitHub have rustup:

- The action reads `channel`, `components` and `targets`, but not `profile` (checked in December 2026, v1.3.5).
- It downloads the latest `yq` in each run, without a pinned version. That is a risk in a workflow that publishes.

`uv run pytest tests/scripts/test_rust_toolchain.py` checks the file, and that no workflow or script names another Rust.

### Agent skills

**Skills from `sugatoray/aiskills`** are in [`.agents/skills/`](../.agents/skills/) for Codex. `.claude/skills/` has symlinks to them for Claude Code.

- `skills-lock.json` records their sources and hashes.
- To add one, run `npx skills add sugatoray/aiskills -s SKILL -a codex -a claude-code -p`.
- To update them, run `npx skills update -p`.
- `stata-recipes` and `newsletter-ai` are left out on purpose.

**This repository's own skills** are in [`skills/maint/`](../skills/maint/). They have the same structure as those in `.agents/skills/`. Each one has a symlink in `.agents/skills/` and in `.claude/skills/`.

| Skill | What it does | Tests |
| --- | --- | --- |
| [`update-commit-authors`](../skills/maint/update-commit-authors/SKILL.md) | Rewrites local commits to Sugato Ray as author and committer, with `Co-authored-by` trailers for Sugato Ray and the agent | `uv run pytest skills/maint/update-commit-authors` |
| [`update-banners`](../skills/maint/update-banners/SKILL.md) | Changes and rebuilds the [README banners](#banners) | `uv run pytest skills/maint/update-banners` |
| [`simple-docs`](../skills/maint/simple-docs/SKILL.md) | Rewrites a guide in simple language and checks that no fact is lost | `uv run pytest skills/maint/simple-docs` |

## Commit messages

Write each commit subject as a [Conventional Commit](https://www.conventionalcommits.org/en/v1.0.0/): `type(scope): description`. Write the description in the imperative and in lower case. For example: `feat(engine-api): serve image pulls through images/create`.

| Type | Use it for |
| --- | --- |
| `feat` | A new feature |
| `fix` | A bug fix |
| `docs` | Documentation, changelogs and scrolls |
| `test` | Tests |
| `refactor` | A change to the code that does not change behaviour |
| `build` | Packaging, npm, the Makefile, versions and licences |
| `ci` | Workflows |
| `chore` | Repository upkeep, skills and the cloud environment record |

- **Scope:** optional. It names the area:
  - Engine: `image`, `registry`, `containers`, `volumes`, `network`, `compose`, `cli`, `engine-api`, `events`, `builder` and `buildkit`.
  - Desktop: `machine`, `guest`, `bridge` and `desktop`.
  - Repository: `npm`, `licences`, `skills`, `scrolls`, `changelog`, `maintainers`, `env`, `dashboard` and `deps` (Dependabot).
- **Breaking change:** put `!` after the type or scope, and add a `BREAKING CHANGE:` footer.
- **Authors:** Sugato Ray is author and committer. Add the `Co-authored-by` trailers that [`/update-commit-authors`](../skills/maint/update-commit-authors/SKILL.md) writes. That skill does not change subjects.
- **Rewriting a subject:** do this only on unpushed commits, or when the user permits a force-push. Then:
  - Keep the trees and both timestamps.
  - Update each place that names an old hash: the scrolls, changelogs, skill examples and the PR description.

## Keeping Changelogs Updated

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and versions follow [Semantic Versioning](https://semver.org/spec/v2.0.0.html):

- **MAJOR** (`x.0.0`): a change that can break existing use, such as:
  - **CLI:** a removed or renamed command, option or alias, a changed default,
    an option that becomes required, or a different meaning, exit status or
    output format that scripts may rely on.
  - **Settings and data:** a removed or renamed environment variable, or a
    data folder layout that an existing installation can't use.
- **MINOR** (`0.x.0`): something new that keeps existing use working, such as a
  new command, option or alias.
- **PATCH** (`0.0.x`): a fix that changes nothing else.

While the version is `0.y.z`, a minor bump may still include breaking changes;
they are listed under **Changed** or **Removed** with a note.

### Changelogs of the companion packages

Each package in `src/platform-packages/` has its own `CHANGELOG.md`, which npm publishes with it. It links to [Bocker's changelog](../src/packages/bocker/CHANGELOG.md) at the top, and lists only what changed in that package.

**When you change a package,** write it under `[Unreleased]` in the changelog of each package that the change reaches:

| Change | Packages |
| --- | --- |
| youki or its patches | Linux clients and VM images |
| Alpine, the kernel or `guest/` | VM images |
| vfkit, the port forwarder, the start or stop of the VM on a Mac, or another fix for the Mac only | macOS clients |
| WSL2 support | Windows clients, and the Windows VM images if `guest/` changes |
| BuildKit or RootlessKit | `bocker-buildkit-*` and VM images |
| The rest of the `bocker` program | None. Bocker's changelog has it. |

**For a new version,** `bump-version.cjs` turns `[Unreleased]` into the entry of the version. If nothing is there, it writes “No changes specific to this package”. Check that this is true.

- All packages list the same versions and dates as Bocker's changelog. If you change a date there, change it in all of them. `npm test` compares them.
- An edit to one of these changelogs does not need a new VM image run. If you edit the changelog of a VM image package after that run, the package keeps the older text.

## Docker compatibility and tests

### Steps for a change

1. Find the behavior to match in the [Docker CLI comparison](../docs/docker-cli-parity.md). The [prioritized checklist](../docs/.scrolls/PLAN.md) tracks the work.
2. Add a regression test that fails.
3. Implement the behavior. For a Docker command, match its arguments, stdout, stderr and exit status.
4. Run the full test suite.
5. Update the records below in the same change.

### Docker parity notes

[`notes/cli/`](notes/cli/README.md) is the shared plan for the command line, for all sessions that work at the same time.

- [`PARITY_GAPS.md`](notes/cli/PARITY_GAPS.md) sorts each difference from Docker: by design, not built yet, or to discuss. Do not build one of the last group before the maintainer answers.
- [`ROADMAP.md`](notes/cli/ROADMAP.md) has the items for 0.37.0 to 0.40.0, with their files and order. It also has the rule for each file that two sessions can change, such as the changelogs and `cli.json`.
- [`COMPARE_WITH_DOCKER.md`](notes/cli/COMPARE_WITH_DOCKER.md) shows how to run real Docker beside Bocker.

Read them before you take an item. When an item changes its scope, update the roadmap in the same change.

### Records to keep current

- **[`FEATURES.md`](FEATURES.md)** is the feature inventory.
  - Update it when you add, change or remove a feature.
  - Record the supported options and the limitations.
  - Give each feature a `###` heading below its `##` area. The dashboard shows one inventory entry for each heading, with all of the text below it.
  - Use only paragraphs, nested lists, tables, bold text, code spans and links. The dashboard cannot show other Markdown, such as code blocks.
  - Put planned work in the prioritized checklist, not here.
- **[`DOCKER_DEVIATION.md`](DOCKER_DEVIATION.md)** lists each supported feature that behaves differently from Docker. It gives the reason and any way to get Docker's behavior.
  - Update it in the same change that adds, alters or removes a deviation.
  - Tell the reader of the pull request about the deviation.
  - Put missing features in the parity table and gap analysis, not here.
- **[Feature dashboard](../docs/feature-dashboard.html)** is a standalone snapshot. After you edit the checklist, feature inventory or gap analysis:
  1. From the repository root, run `python scripts/refresh_dashboard.py`.
  2. In the inline JSON, review the area and title of new checklist items. Also review the “UAT pending” and “Runtime support” panels.
  3. Run `python tests/scripts/test_refresh_dashboard.py`.
  4. Commit the new HTML.

The mark of a ticket in `PLAN.md` sets its status on the dashboard:

| Mark | Status |
| --- | --- |
| `[x]` | Implemented |
| `[u]` | UAT pending: built, and waiting only for a user acceptance test |
| `[~]` | WIP: the work has started, and parts are left to build |
| `[ ]` | Remaining |

The refresh stops at any other mark. The dashboard percentage counts only the implemented tasks, and gives each the same weight. The inventory includes features that are not in the checklist.

### Run the checks

From the repository root, run:

```sh
make tools   # once: rustfmt, clippy and the pinned cargo-deny (a checked release download)
make hooks   # once in each clone: check the formatting before each commit
make lint    # rustfmt and Biome formatting, clippy, cargo-deny and the Biome linter
cargo test --locked --manifest-path src/packages/bocker/Cargo.toml
```

The [`Makefile`](../Makefile) holds the formatters and linters. The **Bocker lint** workflow ([`bocker-lint.yml`](../.github/workflows/bocker-lint.yml)) runs the same targets. The build matrix is separate, in `bocker-desktop.yml`.

| Command | What it does |
| --- | --- |
| `make help` | Lists the targets |
| `make hooks` | Turns on the [Git hook](#git-hook) |
| `make fmt` | Formats Rust and JavaScript in place |
| `make clippy` | On Linux, checks every target of the full and the client builds. On macOS, checks the binary and its unit tests, because the integration tests are Linux-only. |
| `make clippy-cross` | Checks the Windows code from Linux with cargo-zigbuild. To get cargo-zigbuild from uv, run `uv run --group build make clippy-cross`. |
| `make deny` | Checks dependency licences, advisories, bans and sources against [`src/packages/bocker/deny.toml`](../src/packages/bocker/deny.toml) |
| `make biome` | Lints the JavaScript with the rules in [`biome.json`](../biome.json), and fails on warnings |
| `make test-python` | Runs the [Python tests](#python-tools) with pytest |
| `make test-rust` | On Linux, runs the Rust unit tests and all integration suites. Run it as a regular user, not as root. |
| `make test-dashboard` | Checks the registry dashboard in a browser that you have. Name another one with `CHROME=/path/to/chrome`. |
| `make test-ui` | Checks the browser interface in a browser, with a stand-in for the container runtime. Run it as a regular user. It uses the same browser setting. |
| `make test-ui-webkit` | The same check in WebKit, the engine of Safari. Playwright downloads WebKit first, and installs system libraries with sudo. Both checks go on after a failure, and list all failed parts at the end. |
| `make test-explore` | Checks the Explore section of the browser interface, with a stand-in Docker Hub. It uses the same browser setting. |
| `make test-registry` | Checks the My registry section in a browser, with a real local registry. Do not run it as root. It uses the same browser setting. |

- `make deny` fails on a crate with a licence that `deny.toml` does not allow, and on a new advisory. Each ignored advisory in that file has a reason.
- Biome runs through `npx` at a pinned version. It does not need `npm install`.

### Git hook

[`.githooks/pre-commit`](../.githooks/pre-commit) refuses a commit whose Rust or JavaScript code is not formatted. Git does not turn on the hooks of a repository by itself, so run `make hooks` once in each clone.

- It runs `make fmt-check`, as CI does, on a copy of what is staged. If you format a file and do not stage it again, the hook finds that too.
- It skips a commit that changes no Rust or JavaScript file, and no file that sets the formatting rules.
- When it refuses a commit, run `make fmt`, stage the files again and commit.
- It does not run clippy, cargo-deny or the Biome linter. Run `make lint` before you push.
- While it is on, Git does not run your own hooks in `.git/hooks/`.
- To skip it for one commit, use `git commit --no-verify`. To turn it off, run `git config --unset core.hooksPath`.

`uv run pytest tests/scripts/test_pre_commit_hook.py` tests it.

### Test the client build

Test the client build also. Run these commands from the package directory:

```sh
# Unit tests of the client
cargo test --locked --no-default-features --bin bocker

# The machine suite, with the client binary on the host side
cargo build --locked --no-default-features --target-dir target/client
BOCKER_CLIENT_BINARY=$PWD/target/client/debug/bocker cargo test --locked --test machine
```

- The machine suite then uses the client binary as macOS and Windows do. The stand-in guests still run the full build.
- Run `cargo clippy` for both builds.

To check the code for other systems from Linux:

- `cargo zigbuild` cross-builds `x86_64-pc-windows-gnu`.
- `cargo-zigbuild clippy --bin bocker --profile test --target aarch64-apple-darwin` checks the types in the macOS code and unit tests. Use the Windows target to check the Windows code.
- macOS binaries link only on a Mac, against its SDK.

### Continuous integration

CI runs only when someone asks for it. A push that changes only commit messages or docs does not start the build matrix.

**To start `Bocker desktop` and `Bocker lint`,** do one of these:

- Add the `run-ci` label to a pull request.
- Comment `/run-ci` on the pull request. This works only for an owner, member or collaborator.
- In the Actions tab, use **Run workflow**.

**How the triggers behave:**

- The desktop run removes the label at its end. Add the label again to start a new run.
- The comment uses the workflow files on the default branch (`master`), so it works only after they are merged there. Its runs do not show as checks on the pull request.
- A later trigger on the same pull request cancels the run in progress. Other labels and comments do not.
- The `stop-ci` label, or a `/stop-ci` comment, cancels the `Bocker desktop` and `Bocker lint` runs of its pull request, including those that a `/run-ci` comment started. It does not stop other pull requests, or runs started with **Run workflow**. `stop-ci` and `run-ci` are then removed. Add `run-ci` to start CI again. Like `/run-ci`, the comment works only for an owner, member or collaborator, and only once the workflow files are on `master`.
- Another label also starts both workflows, with every job skipped. GitHub shows only the newest run of a workflow on a pull request, so the skipped run hides the real one for up to about a minute. Do not add `run-ci` again: that cancels the real run. The workflow `bocker-ci-label.yml` deletes the skipped runs, and then the real run shows again. If you add a workflow that starts on a label, add it to `WORKFLOWS` in that file.

One workflow runs by itself: the weekly [check for updates of the bundled programs](#updates-of-the-bundled-programs).

**What `.github/workflows/bocker-desktop.yml` runs:**

- On Linux: the client build, the machine suite, and all npm package tests (`npm ci` and `npm test` from the repository root).
- On Linux also: the [Python tests](#python-tools) (`make test-python`).
- On Linux, in the job **Linux (engine suites)**: all Rust unit tests and integration suites (`make test-rust`), then four checks in a browser: the [registry dashboard](#registries-and-oci-archives) (`make test-dashboard`), the [browser interface](#browser-interface) (`make test-ui`, and `make test-ui-webkit` in WebKit) and its Explore (`make test-explore`) and My registry (`make test-registry`) sections.
- On macOS (arm64 and Intel) and Windows: unit tests, and installs of the packed tarballs. The Intel unit tests are only compiled, because Rosetta on the runner can give wrong results.
- On all four runners: the platform package tests under Node.js 22.

The native staging test compiles an executable that reports a version. On Windows, run the platform package tests from Git Bash with `rustc` on PATH.

To read the results, run `gh api repos/sugatoray/bocker/actions/runs?branch=BRANCH`.

**User namespaces:** the machine suite needs unprivileged user namespaces, because the stand-in vfkit runs its guest in one. Other Rust suites also make them. Ubuntu 24.04 restricts them through AppArmor unless `kernel.apparmor_restrict_unprivileged_userns=0`.

**Cargo caches:**

- To warm the dependencies, use **Actions → Bocker desktop** or **Bocker lint → Run workflow**. Select the default branch or `feat/add_bocker`. Each dispatch runs that workflow in full.
- Successful `run-ci` jobs also save dependencies for later commits on the same PR.
- The `/run-ci` comment only restores caches.
- Read [CI timings and cache costs](notes/ci/CI_SPEEDUP.md) before you decide when to warm them.

### Shell checks on a Linux host

These checks need the binary and a Docker archive of `alpine:3.22`. Run them on a Linux host or guest that permits rootless namespace mounts. The [package build and test instructions](../src/packages/bocker/README.md#build-and-test) give the commands.

All the scripts are in `tests/packages/bocker/`. Give each one the absolute path of the binary, and then the archive: `tests/packages/bocker/runtime.sh BOCKER ALPINE_ARCHIVE`.

| Script | What it checks | Notes |
| --- | --- | --- |
| `runtime.sh` | Imports a root filesystem tar, and runs its default command and environment by short ID. Also runs the restart command with the bundled runtime. | |
| `identity.sh` | Live rename, name reuse and container IDs, across lifecycle, file and runtime commands | |
| `top.sh` | A shell and its child, with default and custom process columns | |
| `batch.sh` | Partial failures, batch start and stop, and forced removal | Run it in a rootless guest |
| `stop_signal.sh` | The exit status of a workload with a custom stop signal | |
| `stats.sh` | The thread counts of running and stopped containers | Keep shared host counters out of the results |
| `attach.sh` | Interactive stdin against the bundled runtime | Keep each input FIFO private to its own execution |
| `tty.sh` | That stdin and stdout are terminals after run, start and restart | Run it in the Linux guest. Test input and exit status on each execution. |
| `detach.sh` | Two disconnects, and a final read from the same shell | The lifecycle suite checks that the client terminal is restored, and key sequences that are split across reads |
| `pause.sh` | That a periodic writer stops and resumes. Then stops a paused workload. | Needs a guest with delegated cgroup v2 |
| `prune.sh` | Prunes containers by label before and after a workload stops. Verifies that a committed image still runs. | Use the same guest as `pause.sh` |
| `prune_size.sh` | Compares full IDs and a five-byte hard-linked file with Docker prune output | |
| `snapshot.sh` | Diff output, and images committed from live and stopped containers | Run it in the Linux guest |
| `shared_namespace.sh` | Containers that share namespaces. See [Networks](#networks). | Needs a Linux machine where youki works |

More about `snapshot.sh`:

- Set `BOCKER_TEST_FREEZER=1` in a guest with delegated cgroup v2, to verify the default pause and resume.
- To check interoperability, load a committed image in Docker. Then check additions, deletions and environment overrides.

To compare a real terminal with Docker:

1. On a supported host, run `python tests/packages/bocker/terminal_reference.py docker`.
2. Run it again with `bocker`.

Both engines need a local Alpine 3.22 image.

### Features and lifecycle suites

Both suites are in `tests/packages/bocker/`. `features.rs` tests commands that need no runtime. `templates.rs` tests what `--format` and `-f` print, with the output of real Docker as the expected text. `image_options.rs` tests the options of `pull`, `push`, `load`, `save`, `image inspect` and `images`, with a real `bocker registry serve`. `image_options/multi_platform.rs` does so for images with several platforms. The layout of the `images` table for terminals has unit tests in `src/image/table.rs`. `tests/packages/bocker/lifecycle.rs` uses a disposable fixture as the runtime.

**`lifecycle.rs` covers:**

- Command order, lock behavior, environment files, labels and filtered pruning.
- Grouped aliases, together with their top-level commands. Include missing references between valid ones for batch commands.
- Compose volumes and `run --rm` cleanup, because these need `compose up` and an attached run that finishes. `run --rm` uses the `exits` workload, so that the container exits on its own.

`lifecycle/compose.rs` is a module of this suite. It tests `compose up` (attached), `run`, `exec`, `stop` and `restart`.

**The code of Compose**, in `src/compose/`:

| File | What it has |
| --- | --- |
| `cli.rs` | The options and commands, and which function runs each one |
| `project.rs` | Finds, reads and checks the files. `Loaded` is the project that a command gets |
| `merge.rs`, `include.rs` | Several files as one, and what a file takes from others with `include` and `extends` |
| `canonical.rs` | The long form of each setting, in which `config` prints it |
| `model.rs` | The types of the settings in a file |
| `settings.rs` | The settings that are also options of `run`, and how they become those options |
| `resources.rs` | Volumes, networks, secrets and configs: their types, and how a service gets them |
| `service.rs` | Turns a service into the options of a container |
| `scale.rs` | How many containers a service has: the settings, `--scale` and the command `scale` |
| `develop.rs`, `watch.rs` | The setting `develop.watch` and which files it takes, and the command `watch`, which `up --watch` uses too |
| `owned.rs` | Which containers belong to which service, with their numbers, which are orphans, and whether a service changed since its container was made |
| `config.rs`, `build.rs`, `pull.rs`, `create.rs`, `up.rs`, `run.rs`, `lifecycle.rs`, `rm.rs`, `down.rs`, `ps.rs`, `logs.rs`, `stats.rs` | The commands. `build.rs` also has the settings of `build`, `run.rs` has `exec`, and `lifecycle.rs` has `start`, `stop`, `restart`, `pause`, `unpause` and `kill` |
| `files.rs` | The commands `cp`, `export`, `commit`, `attach` and `push` |
| `report.rs` | The small commands that only show something: `images`, `ls`, `port`, `top`, `events`, `version`, `volumes` and `wait` |
| `members.rs` | The containers of a project for the commands that report. It adds the services that the files no longer have to what `owned.rs` finds |

The label `com.docker.compose.config-hash` of a container has the hash of its service. If you change how Bocker writes a setting of a service, this hash changes, and the next `up` replaces the containers. Thus leave out a new setting that is not set (`skip_serializing_if`). What `config` prints makes no difference: it comes from the document, not from the types.

A service can have several containers. Ask `service_containers` for them, and don't make a name from the service: the lowest number can be another one than 1. `Start::prepare` in `up.rs` decides which containers stay, are replaced or go, before the first one changes. The number of containers is not in the hash, so another number replaces none.

`watch.rs` looks at the files again and again, and doesn't use inotify: the shares of macOS and Windows carry no events into the VM. It does not compare inodes, which a share can change. `files::update` copies into a container. The files of other users of the container are not open to the user who runs Bocker, so the helper process `internal-update-files` does the work in the user namespace of the container. The stand-in runtime has none, so only `workflows.sh` tests the owners. An error other than “not found” while it looks never counts as a deletion, because the share can be away for a moment.

An attached `up` marks a service as disturbed (`Session::disturb`) while `watch` replaces or restarts its containers. Without this, the end of the old container would end the `up`.

With `--dry-run`, a command says what it would do and changes nothing. Each place that changes the store or a container asks `dry_run()` first. If you add such a place, do the same, and add the command to `compose_dry_run.rs`, which checks that no file changed.

`compose_settings.rs` tests the settings, `compose_builds.rs` those of `build`, `compose_resources.rs` the volumes, networks, secrets and configs, and `compose_includes.rs` `extends` and `include`. `compose_config.rs` tests what `config` prints, and `compose_dry_run.rs` the options of `compose` itself. `compose_commands.rs` tests what `config`, `build` and `down` print, `compose_lifecycle.rs` the commands and options that create, replace and remove containers, `compose_scaling.rs` several containers for a service, `compose_waiting.rs` `up --wait`, `compose_watch.rs` `watch` and `up --watch`, and `compose_reports.rs` those that only look at them, such as `ps` and `logs`. Such a command goes into `Action::reports`, so that it also works with `-p` and without a file. Put the tests of a new command there or in a suite of its own.

**Rules for `lifecycle.rs`:**

- Run pruning checks in a disposable `BOCKER_HOME`.
- Keep the fixture on the same filesystem as the test binary, so that parallel tests can hard-link it.
- Keep the short-lived workload test synchronized with the status poll, so that the launch race stays reproducible.

**The fixture runtime:**

- The `splitter` workload covers separate output streams.
- The `resizer` workload covers terminal resizing. It uses the pseudoterminal that `BOCKER_TEST_PTS` names as its stdin, so that the test can read the window size that the client applied. The test owns that pseudoterminal.
- The monitor never passes `--detach` to the runtime. Thus `attached` keeps running and `exits` exits 37 under it, which is what the restart and health tests need.
- `exec` copies the process file to `runtime/<name>/probe.json`. It exits with the code in `<store>/<name>.probe-exit`, and sleeps when `<name>.probe-sleep` exists. Health tests can thus control probes before the container starts.
- `update` copies the `-r` resources file to `runtime/<name>/resources.json`.
- To inject stored output, a test appends multiplexed frames to `output.frames`.

**How tests read results:**

- `inspect` prints an array in Docker's layout, so tests read `[0]` of it. The runtime spec is in `containers/<key>/config.json`.
- Lifecycle tests read `ps` through `ps_rows`/`ps_row`, which cut each line at the column offsets of the header. Match STATUS by prefix or suffix (`Up `, `Exited (37) `, `(Paused)`), because durations vary.
- Each execution records `started-at`. The exit time is the modification time of the `exit-code` file.
- Limits and security options: create the container in `features.rs`, and read `containers/<name>/config.json`.
- Volumes and mounts: `features.rs` reads `volumes/<name>/volume.json`, `_data`, and the `config.json` of the container.
- Foreground detach: tests capture the client output in files. A client that fails to detach leaves the fixture runtime with its pipes open.

**User tests in `features.rs`** use the `Users` fixture, so that they never depend on `/etc/subuid` of the host. It supplies:

- Images with passwd and group files.
- `BOCKER_SUBUID_PATH` and `BOCKER_SUBGID_PATH`, which point to test ranges.
- A `PATH` with stub `newuidmap` and `newgidmap`.

**Port publishing:**

- `features.rs` checks the rules from `containers/<name>/publish.json`.
- The relay joins the namespaces of the container, so it cannot run in this suite. The UDP relay and range expansion have unit tests in `src/containers/ports.rs`.
- The `port` lifecycle test writes `ports.json` in place of the relay.

**File copies:** `tests/packages/bocker/container_files.rs` starts no engine. It checks Docker-style copy paths, symlinks, hard links, tar streams, export, and filesystem changes against the original image.

### Suites with a runtime that runs commands

`tests/packages/bocker/stand_in/mod.rs` is a small store for new suites, with a stand-in for youki. It runs a `/bin/sh` command on this computer, so a test can read its output, its environment and its exit status. Other containers run until they are stopped. `command_groups.rs`, `exec.rs`, `container_logs.rs`, `container_names.rs`, `namespaces.rs`, `run_options.rs`, `exit_statuses.rs`, `label_filters.rs`, `network_options.rs`, `container_cleanup.rs`, `devices_and_volumes.rs`, `mac_addresses.rs`, `log_options.rs`, `container_sys.rs`, `network_long_form.rs`, `compose_commands.rs`, `compose_settings.rs`, `compose_resources.rs`, `compose_builds.rs`, `compose_lifecycle.rs`, `compose_reports.rs`, `compose_files.rs`, `compose_includes.rs`, `compose_config.rs`, `compose_dry_run.rs`, `compose_scaling.rs`, `compose_waiting.rs`, `compose_watch.rs`, `api_stats.rs`, `api_create.rs`, `api_networks.rs`, `process_columns.rs`, `container_owners.rs`, `container_mounts.rs` and `file_owners.rs` use it. To use it in a new suite, write `mod stand_in;`. `stand_in/api.rs` starts the Engine API on that store, and reads its answers.

### Stored output

`output.frames` in the folder of a container holds what it wrote. `src/containers/execution/streams.rs` has the format, and `src/containers/logs.rs` makes lines of it for `logs` and the Engine API.

- Each frame has its stream and its time. Frames from before 0.37.0 have no time, and the reader takes both.
- A frame with a time and no output is the end of a stream in one run.
- With `--log-opt max-size`, older files get a number after the name, such as `output.frames.7`. Numbers only grow while older files are there, and a file keeps its number, so that a reader finds the next one.
- A reader notices that the writer went on by the inode of `output.frames`. It reads the rest of its open file first.
- `src/containers/log_driver.rs` has the limits of each `--log-driver`.
- The monitor writes the file for detached and TTY runs. For other foreground runs, the client does, in `execution/foreground.rs`.

### The end of a container

`record_end` in `src/containers/execution.rs` records the end of every run: it waits for the signals on their way (`signal.lock`), leaves the networks, writes the `stop` event if a stop waits for this end (`stop.lock`), then the `die` event, and writes the `exit-code` file last. This is Docker's order: `kill`, `disconnect`, `unmount`, `stop`, `die`. Code that does something after the end, such as a removal, waits for that file with `await_recorded_end`.

- **Detached and TTY runs:** the monitor records the end, and removes a container with the marker `remove-on-exit`.
- **Other foreground runs:** the client records it. The runtime is not the client's child, but that of the hidden `bocker internal-keeper`, because only a parent gets the exit status. If the client is gone by then, the keeper records the end and removes the container. It saves no output.
- A container keeps its folder, its key, when it is renamed. Use `container_at` for a key, and `resolve_container` only for what a user typed.
- `tests/packages/bocker/container_cleanup.rs` checks this.

### Shared namespaces

`src/containers/namespaces.rs` has the options that share something with the host or another container.

- `start` writes the path of the other container's namespace into the spec, so it is right after each restart of that container.
- `/dev/shm` is a mount, not a part of the IPC namespace. The hidden `bocker internal-share-memory` is a hook of the runtime that takes it from the other container.
- In a shared PID namespace, the kernel does not end the other processes with the first. Bocker does it with `cgroup.kill`. It writes only to a cgroup whose last part is the folder name of the container, and never to one that Bocker is in.

### Files of other container users

`src/containers/user_namespace.rs` works on files that other container users own or have closed. `rm`, `cp`, `export`, `diff` and `commit` give their work as a `Task` to the hidden `bocker internal-as-container-root`, which enters a user namespace with the container's users and is root there. Where the computer allows no such namespace, `cp` and the others do the work as the user. Give a new command on a container's files a `Task` too. `container_owners.rs` tests it, and skips itself without `newuidmap`.

For `cp`, the same helper enters a mount namespace too, and `src/containers/files/mounts.rs` mounts the volumes and binds of the container on its root filesystem there. It takes them from `config.json`, so it also has the network files of the last start. `Scope::container_with_mounts` lets a copy go into these mounts. All other commands use `Scope::container`, which refuses to cross into a mount. `container_mounts.rs` tests it.

Code that unpacks or reads a whole root filesystem uses `with_all_users` in place of a `Task`. It runs a closure in a copy of the process, as root of a user namespace with all the user's IDs. Keep these rules:

- The closure can't change the memory of its caller. It returns what the caller needs, and that travels as JSON. An error arrives as text only.
- Without subordinate IDs, the closure runs in the process itself, as the user. Then `Ids::has_others` is false. `where_permitted` tries the work as the user first.
- `layers::apply` gives files their owners. An owner that has no ID on this computer becomes root on disk. The builder keeps such owners in `Files::owners`, and writes them into the layer.
- `file_owners` in `container.json` says whether the container got the owners of its image. `diff`, `commit` and sizes unpack the image in the same way, so that containers of older versions show no wrong changes.

`file_owners.rs` tests it, and skips itself without `newuidmap`. A test that changes files of a container from outside must expect files of other users.

### Commands with a keeper

`src/containers/exec.rs` runs `exec`. A command that can go on without its client, with `-d` or `-it`, gets a keeper: the hidden `bocker internal-exec`, in a session of its own.

- The keeper starts the command with youki's `--detach`. It is a subreaper, so the command becomes its child, and it gets the exit status for the `exec_die` event.
- It takes the command's terminal from youki's `--console-socket`, keeps it, and passes a copy to the client. When the client is gone, it reads the terminal empty, so that the command does not stop at a full one.
- `compose exec -d` uses it also. The Engine API keeps its own exec sessions, in `src/engine_api/exec.rs`.
- A stand-in for youki must write the file of `--pid-file` after `exec --detach`.

### Exit statuses

`src/main.rs` has the rules for both builds: `failure_status` for a command that fails, and `usage_status` for a command line that clap refuses. `tests/packages/bocker/exit_statuses.rs` has the cases, recorded with Docker.

- youki returns 255 when it can't start a program, but a program can return 255 too. `src/containers/failure.rs` reads youki's messages to tell them apart, and finds 126 or 127 in them. When you update youki, check its messages against that file.
- `run` finds the messages in the container's standard error. `exec` has youki write them to a file with `--log`, so that they never mix with the output of the command. A stand-in for youki must accept `--log FILE --log-format json` before `exec`.
- Only the commands that call `exit_status` return the status of a `Failure`. For the others, such as `start`, it is an error as any other, with status 1.

### Node.js suites

| Command | What it checks |
| --- | --- |
| `node --test tests/packages/bocker/attach_launcher.cjs` | Direct-PID signals, Ctrl+C in a terminal (needs `python3`) and the older Node fallback |
| `node --test tests/packages/bocker/buildkit_packages.cjs` | The optional BuildKit packages |
| `node --test tests/packages/bocker/platform_packages.cjs` | The packages for each platform |

- **`buildkit_packages.cjs`** builds stand-in upstream archives with matching pins. Then it checks:
  - `fetch-buildkit.sh`: digests, output and usage.
  - `stage-buildkit-package.cjs`: manifests and the lists of packed files.
- **`platform_packages.cjs`** makes fake `node_modules` trees, and overrides `process.platform` and `process.arch`. It checks:
  - The lookup order of the launcher.
  - The launcher's messages for macOS, Windows, a missing Linux package and an unknown platform.
  - The prepack check, and staging (packed with `npm pack --dry-run`).
  - The argument check of the build script.
- `BOCKER_PACKAGE_ROOT_PATH` points the scripts at a test directory.

### Command bridge

`tests/packages/bocker/bridge.rs` runs `bocker guest-agent` on a Unix socket, and the client through `BOCKER_HOST`. The hidden `--exec` option makes the agent run `/bin/sh` in place of Bocker. Thus the tests can check terminals, resizes, signals, input and the environment without containers.

### Engine API

`tests/packages/bocker/engine_api.rs` tests `bocker system service` over its socket. It uses raw HTTP. It also uses the real `docker` CLI, when one is on `PATH` or `BOCKER_TEST_DOCKER` names one. No Docker daemon is necessary. The Ubuntu `docker.io` package supplies the CLI and the Compose plugin.

Each Engine API slice in `docs/design/engine-api.md` starts with tests that fail in this file.

Later endpoints have suites of their own, such as `api_create.rs` and `api_stats.rs`. `stand_in/api.rs` starts the service for them on the small store of `stand_in/mod.rs`, and reads an answer document by document, so that a test can follow a stream.

**Where the code is:**

| File | What it holds |
| --- | --- |
| `src/engine_api/read.rs` | Handlers that only read |
| `src/engine_api/write.rs` | Handlers that change the store |
| `src/engine_api/create.rs` | The newer settings of `POST /containers/create`, as arguments of `bocker create`. A new `run` option that Docker sends gets its line here. |
| `src/engine_api/stats.rs` | The samples of `docker stats`. `src/containers/stats.rs` reads the numbers, also for `bocker stats`. |
| `src/engine_api/platform.rs` | The `platform` setting of a request |
| `src/engine_api/manifests.rs` | The platforms of each image, for `docker images --tree` |
| `src/engine_api/http.rs` | The HTTP server: one request per connection, chunked streams and hijacking |
| `stream.rs` | Streams for logs, attach and wait |
| `exec.rs`, `pull.rs`, `events.rs` | Streams for exec, pull and events |
| `images.rs` | Streams for save, load, build and imports |
| `push.rs` | `/auth` and push |
| `src/containers/engine.rs` | Container documents and filters. It shares the `ps` status text. |

**Rules for handlers:**

- **Streams:** a streaming handler returns an `Outcome::Stream` or an `Outcome::Hijack`. `wait` must stream, because the Docker CLI waits for its response head before it sends `start`.
- **Create flags:** `POST /containers/create` builds `bocker create` arguments and parses them with the clap `Create` of the CLI. A new create flag needs a line there also.
- **Prune:** the CLI and the API call the same functions: `prune_containers_matching`, `image::prune::prune_images`, `prune_networks` and `prune_volumes`. Keep confirmation and printing in the CLI.
- **Events:** changes record their events where they happen. A new kind of change needs a call there, and a line in an `events` test.
  - `Store::container_event` in the container code.
  - Image `tag`, `untag` and `delete`, when `save_index` compares the index.
- **Digests:** `save_index` prunes the `digests` map of the store index (image ID to `repository@sha256:...`). No removal path needs to change it.
- **Large bodies:** request bodies are read into memory, up to `MAX_BODY` (16 MiB). A larger body gets a 413.
  - The routes in `streams_body` in `engine_api.rs` are the exception: `/build`, `/images/load` and `/images/create`. They get an `http::Body` reader through `Request::take_body`.
  - Add a route to `streams_body` when its body can be large.
  - A `Body` drains the rest of itself when it is dropped. Thus a handler can refuse a request and not read it.
- **Builder variables:** `src/builder/substitution.rs` substitutes variables. It escapes each value for the parser that reads the instruction next: shell words, JSON or raw. A new instruction that substitutes needs an entry in `builder::substitution`.

**The test service:**

- It links `bocker` next to a stand-in `youki` script. Thus tests can start, pause and resume containers, have one exit with status 37 (`exits`), and run health probes.
- When the first argument of a process is `/bin/sh`, the stand-in runs it on the host, for `run` and `exec`. Thus tests can use real output, input, exit codes and terminals.
- When a spec names the user and network namespaces of the network holder, the stand-in joins them with Python's `os.setns`. Thus containers on user-defined networks start. Compose's default network is one of these.
- A `Registry` helper runs `bocker registry serve` for pull and push tests.
- The Docker CLI builds through buildx by default. Tests set `DOCKER_BUILDKIT=0` to reach the classic `/build`.

### Engine API through the VM

`tests/packages/bocker/engine_vm.rs` tests the Engine API through the VM.

**How it works:** vsock loopback does not connect on every host (it times out here). Thus the tests use a stand-in for the guest:

- The "guest" is a `system service` on a Unix socket, with its own store.
- The `--forward` option of the host relays to it.
- The tests use raw HTTP, and the real `docker` CLI when it is installed.

**What it checks:**

- `BOCKER_HOST` does not send `system service` through the bridge, and `-H vsock://:PORT` binds.
- **Paths:** the tests share a host directory that does not exist on disk (`mac/Users/me`) as `vm/Users/me` in the guest. Then they:
  1. Import a one-file image into the guest store.
  2. Create containers through the forwarder: with raw HTTP, with a chunked body, and with the real `docker create` when it is installed.
  3. Read the bind sources back from the socket of the guest.
- **Replies:** container documents show host paths through the forwarder, and guest paths on the socket of the guest. The tests also run the real `docker inspect` when it is installed.
- **Socket mounts:** the tests set `BOCKER_VM_DOCKER_SOCKET` to the socket of the stand-in guest, because the default `/run/bocker/docker.sock` exists only in the guest. One test does not set it, and expects the 400 of the guest that names that path.

**Related tests:**

- Windows drive paths have unit tests in `src/engine_api/forward.rs` and `src/bridge/paths.rs` (`to_host`).
- Host-folder volumes have tests in three suites:
  - `features.rs`, from the CLI: `host_folder_volumes_*`, and `mount_volume_opts_*` for `--mount volume-opt=`.
  - `engine_api.rs`, through `POST /volumes/create`.
  - `engine_vm.rs`, through the forwarder: raw HTTP, and the real `docker volume create`/`inspect`.
- The QEMU guest self-test reaches port 2375 of the guest with `--forward vsock://1:2375`, and its socket with `--forward unix:///run/bocker/docker.sock`. It also runs a container with that socket mounted.

### Service activation

`tests/packages/bocker/service_activation.rs` tests that the service starts on demand.

- **Listening socket:** the test gives the service a socket as systemd does.
  - The socket is descriptor 3, through `pre_exec`. `dup2(3, 3)` keeps close-on-exec, so a listener that is already descriptor 3 needs `fcntl`.
  - `sh -c 'LISTEN_PID=$$ exec ...'` sets `LISTEN_PID`. Rust builds the environment of a child before it forks, so `setenv` in `pre_exec` changes nothing.
- **Real systemd:** the test also runs the real `systemd-socket-activate` when it is installed.
- **Idle exit:** the test checks `--idle-timeout`, and that an open connection keeps the service running.
- **`ping`** has a read timeout. Thus a missing server fails the test and does not hang it.
- **`--install` and `--uninstall`:**
  - A stand-in `systemctl` on `PATH` logs its arguments. When `STANDIN_SYSTEMCTL_FAIL` is set, it fails as it does without a user bus.
  - One test runs the real `systemd-analyze --user verify` on the units.
  - Stand-in `buildkitd`/`rootlesskit` shell scripts on `PATH` make `--install` add the BuildKit units.
  - To enable the units for real, you need a host with a user systemd instance.

### Dockerfile builds

Six suites in `tests/packages/bocker/` build Dockerfiles. Those with `RUN` steps need `unshare` and unprivileged user namespaces.

- `build_mounts.rs` tests `RUN --mount`, `RUN --network` and the layer cache.
- `dockerfile_parser.rs` tests heredocs, parser directives and continued lines. Its expected results come from the real `docker build`.
- `dockerfile_copy.rs` tests the sources and options of `COPY` and `ADD`. Its expected results come from the real `docker build` too.
- `dockerfile_add.rs` tests `ADD` of Git repositories, `--unpack` and `--chmod` with letters. It starts a `git daemon` on the loopback address, so it needs `git`.
- `dockerfile_stages.rs` tests which stages run, and files that their owner can't read. Run it as a user other than root, or the second part tests nothing.
- `build_options.rs` tests the options of `build`, stdin and `.dockerignore`. With `FAKE_SPEC=FILE`, the stand-in youki writes the spec of a step to `FILE`.

All use the fixture in `build_fixture/mod.rs`:

- The stand-in youki is a Python script next to a hard link of the binary, as in `engine_api.rs`. It does these steps:
  1. It enters new user and mount namespaces with `unshare -Urm`.
  2. It makes the bind and tmpfs mounts of the spec in the root filesystem.
  3. It uses `chroot`, and runs the process.
- The base image holds `/bin/sh` of the host, and the libraries that `ldd` lists. Thus its Dockerfiles use shell builtins only.
- `src/builder/parser.rs` reads the Dockerfile. `--change` and `ONBUILD` triggers use it too. `src/builder.rs` runs the instructions.
- `src/builder/plan.rs` finds the stages that the target needs, and checks the others. A new instruction or option that reads another stage needs an entry in its `reads`.
- `RUN` is in `src/builder/run.rs`. `COPY` and `ADD` are in `src/builder/copy.rs`.
- `src/builder/git.rs` runs `git` for `ADD`. `src/builder/mode.rs` reads `--chmod`.
- `src/builder/patterns.rs` matches names as Docker does, for `--exclude` and `.dockerignore`.
- `src/builder/context.rs` reads stdin and `.dockerignore`. `src/cli/build.rs` has what only the command does: `-q`, `--iidfile` and stdin.
- The layer cache is in `src/builder/layer_cache.rs`. The key of a step must hold all that the step reads. If a step starts to read something new, add it to `Copy::inputs` in `src/builder/copy.rs` or to `cache_inputs` in `run.rs`. Increase `VERSION` when the key or the result of a step changes.
- The build isn't root, so a file can be closed to it. Use `layer_cache::readable` before you read a root filesystem. It opens what is closed, tells the real modes, and closes it again.
- Cache mounts are in `src/builder/cache.rs`. Each cache has one directory, one `.json` record and one `.lock`. Never delete the lock files, or two processes can lock different files.

### BuildKit

`tests/packages/bocker/buildkit.rs` tests the `bocker buildkit` commands. Each test copies `bocker` beside a stub `youki`, as installed. The tests read the tested versions from `scripts/buildkit.pins`, which `src/buildkit.rs` embeds with `include_str!`.

**`bocker buildkit info` (`src/buildkit.rs`):** the tests clear the environment and set `PATH` to a scratch `bin/`. Stand-in `buildkitd` and `rootlesskit` scripts print versions in the upstream style. The tests check:

- The lookup order and the overrides.
- The version and binaries of the npm package.
- The note about an untested version.
- A checkout, with a copy of the binary in a fake `native/linux-<arch>/`.

`platform_packages.cjs` tests the launcher side: `locateBuildkit` in `bin/platform.cjs`, which sets `BOCKER_BUILDKIT_PACKAGE_PATH`.

**`bocker buildkit start` and `stop`:** the tests use Python stand-ins, so they need `python3`.

- `rootlesskit` records its arguments, runs the rest of its command line as a child, and passes on SIGTERM.
- `buildkitd` serves its `--addr` socket until SIGTERM, or fails with `STANDIN_FAIL`.
  - It answers one line for each connection with `buildkitd heard: …`, so that tests see bytes pass through a relay.
  - It appends its PID to `record.starts`, so that tests can count launches.

**`bocker buildkit serve`:** the tests (`Front`) put its output in `serve.log` and exchange lines through its socket. They also give it a socket as systemd does, as in `service_activation.rs`.

- `start_while_systemd_activates_serve_reports_serve` runs the real `systemd-socket-activate` in front of `serve`, when it is installed.
- `real_on_demand_buildkit_builds_into_bocker` builds with the real stack through `serve`, and waits for its idle exit.

**Builder registration and the Docker context:** a stand-in `docker` keeps builders, contexts and the current context in a JSON file, and logs its command lines. It copies these rules of the real CLI:

- buildx has its own builder for each context.
- `buildx create` is refused for a name that a context uses.
- `context rm -f` resets the current context.

The `system service` tests run the service on its default socket under a scratch `XDG_RUNTIME_DIR`, and wait for its messages.

**`real_docker_buildx_builds_into_bocker`** runs the real stack. If a part is missing, it prints `skipped`. It needs:

- `native/buildkit-linux-<arch>/`, which `scripts/fetch-buildkit.sh` gets.
- A built `native/linux-<arch>/youki`.
- `docker buildx` and `newuidmap`.

It does these steps:

1. It starts `bocker system service` and `bocker buildkit start`.
2. It checks `docker buildx inspect bocker --bootstrap`.
3. It checks that the service created the `bocker` Docker context, and did not switch to it.
4. It builds a Dockerfile into Bocker with `docker --context bocker build`. The Dockerfile has no `RUN` step, so it passes on cgroup v1.
5. It builds again with plain `docker build`, after `docker context use bocker` in the `DOCKER_CONFIG` of the test.

**BuildKit in the VM:**

- The guest self-test builds with `bocker buildkit start`. Then it builds again through `buildkit serve --forward vsock://1:2376`, to the BuildKit that init keeps on port 2376.
- The VM tests in `buildkit.rs` use the `buildkit serve -H unix://…` of a second scene as the guest.
- `real_docker_build_through_the_vm_forwarders_lands_in_the_guest` uses two stores:
  - The guest is the store of the real stack, with its service and a `buildkit serve -H unix://…`.
  - The host is another store, with `system service --forward` and `buildkit serve --forward`.
  - The test builds with `docker --context bocker build`, and finds the image only in the guest store.

### Bocker machine

`tests/packages/bocker/machine.rs` tests `bocker machine` (`src/machine.rs`) on Linux. It runs as an ordinary user, as the other suites do.

**Setup:**

- `BOCKER_MACHINE_DRIVER` names a driver.
- A loopback HTTP server supplies a small stand-in VM image: manifest, kernel, initramfs and root filesystem. `BOCKER_VM_IMAGE_URL` names it, and `BOCKER_VM_IMAGE_SHA256` pins it.
- The `BOCKER_VM_IMAGE_SOURCE_TYPE=npm` tests read a stand-in VM image package through `BOCKER_VM_IMAGE_PACKAGE_PATH`. They check that nothing is downloaded.

**The stand-in vfkit** is a Python script that `BOCKER_VFKIT_PATH` names. It does the following:

- It logs its arguments as JSON lines.
- It runs a real `bocker guest-agent`, with its own `BOCKER_HOME`, on the socket of its `virtio-vsock,port=1024` device.
- It runs a real `bocker system service` for port 2375, so that `system service` on the host can forward to it.
- It copies bytes between the sockets of the Mac and those of the guest as vfkit 0.6.4 does: it does not pass on the end of input of either side.
- It answers `POST /vm/state` on its `--restful-uri` socket.
- It runs the guest processes in their own user and network namespace, with their own loopback, as a VM does. Thus the host reaches a guest port only through the port forwarder.

| Variable | Effect on the stand-in vfkit |
| --- | --- |
| `STANDIN_UDP_ECHO=PORT` | Starts a UDP echo server in the guest, for the UDP forwarding test. Its PID is in `STANDIN_UDP_PID`. |
| `STANDIN_TCP_COUNT=PORT` | Starts a TCP server in the guest that answers only at the end of its input. Its PID is in `STANDIN_UDP_PID`. |
| `STANDIN_BOOT=SECONDS` | The guest does not answer for this time |
| `STANDIN_ACCEPTS=N` | Accepts no more connections after `N`, while the process and its sockets stay, as vfkit does after an accept error |
| `STANDIN_DELAY=SECONDS` | Each connection to the guest waits for this time |
| `STANDIN_FAIL` | Exits 3 with a message |
| `STANDIN_NO_AGENT` | Keeps the agent from starting |

**The stand-in wsl** is a Python script that `BOCKER_WSL_PATH` names. It does the following:

- It keeps distributions in `STANDIN_WSL_STATE/state.json`.
- It prints `--list` output in UTF-16LE with CRLF, as wsl.exe does.
- It checks that `--import` gets the root filesystem of the guest.
- It runs `wsl-agent` as a real `bocker guest-agent --stdio`.
- It runs `--exec wsl-relay PORT SHARES` as a real `bocker internal-relay`. `STANDIN_GUEST_RUN` holds `/run/bocker` of the guest. The services that it starts are killed when the test ends.
- `STANDIN_SETUP_FAIL` makes `wsl-setup` fail.

**Traps:**

- Both stand-ins give the `bocker` on the guest side an environment without any `BOCKER_*` variable, as the real guest has. Otherwise it would use the machine itself and recurse.
- Tests of services that serve forever start them with `ask_service`. It waits a limited time for the socket, and kills them afterwards. Thus a Red run fails and does not hang.
- Run the suite under `timeout` also. A pipe-to-socket `io::copy` once left processes in uninterruptible sleep.

The named-pipe server (`src/bridge/npipe.rs`) has a unit test that runs only on Windows, in the `bocker-desktop` workflow.

### VM image

`tests/packages/bocker/test_guest_image.py` checks the VM image. Its fast tests need no network.

**To build and boot both images:**

1. Install QEMU: `apt-get install qemu-system-x86 qemu-system-arm`.
2. Run `scripts/build-linux.sh`. Do this again after any Rust change, because the images come from `native/`.
3. Run `scripts/fetch-buildkit.sh x64` and `arm64`. The image takes `buildkitd`, `buildctl`, `rootlesskit` and their licences from `native/buildkit-linux-<arch>/`.
4. Run the test with `BOCKER_VM_IMAGE_BUILD="x64 arm64"`. It boots each image twice under QEMU, with the same data disk. The second boot repeats every check on x64. On arm64 it only checks that the data survived, because arm64 is always emulated on the x64 runners.

- An emulated arm64 boot with every check takes about seven minutes. About one minute of this is the boot itself.
- To run one part of the self-test, set `BOCKER_VM_IMAGE_CHECKS` to `containers` or `services`. The release workflow runs the two arm64 parts in parallel jobs. Add a new check to the part that takes less time, and add its line to `CHECKS` in the test.
- To use an existing `dist/guest` again, set `BOCKER_VM_IMAGE_OUT_PATH`.

**The guest self-test:**

- Runs a rootless container, and checks a memory limit.
- Checks that a container's terminal ends each line with a carriage return and a newline.
- Calls the bridge over vsock.
- Mounts a folder on a symlink to `/proc`, in a volume and after a restart. youki must refuse both.
- Publishes a port from the default network, with `--user`, from a named network and from Compose. A Compose service also reaches another by name.
- Runs a command and a health check in a container that runs as another user.
- Checks the restart policy of a container that exits at once, ten short runs on a named network, and ten removals of a running container.
- Builds a Dockerfile on the `buildkitd` that `bocker buildkit start` runs, with youki as its worker.

**BuildKit downloads:** `scripts/fetch-buildkit.sh` gets the releases pinned in `scripts/buildkit.pins` from `github.com`, and their `LICENSE` files from `raw.githubusercontent.com`. It checks every digest, and caches the files in `~/.cache/bocker-buildkit`. To use local copies, set these variables:

- `BOCKER_BUILDKIT_ARCHIVE_PATH` and `BOCKER_BUILDKIT_LICENSE_PATH`.
- `BOCKER_ROOTLESSKIT_ARCHIVE_PATH` and `BOCKER_ROOTLESSKIT_LICENSE_PATH`.

### Updates of the bundled programs

The **Bocker upstream check** workflow ([`bocker-upstream-check.yml`](../.github/workflows/bocker-upstream-check.yml)) runs [`scripts/check_upstreams.py`](../scripts/check_upstreams.py) each Monday. It checks youki, BuildKit, RootlessKit and vfkit, and the Rust that compiles Bocker.

**What it looks for:**

- New stable releases on GitHub. It says when a release is 30 days old, and thus ready to move to.
- Lines in the release notes that mention security.
- Security advisories on GitHub that affect the version that Bocker ships. If the affected range has no upper bound, the script uses the fixed version as the end of the range.
- Flaws in the crates that Bocker's youki is built from. cargo-deny finds them in the RustSec database.

**How it reports:**

- It keeps one GitHub issue up to date, and adds a comment for each new finding.
- It closes the issue when nothing is left.
- If you close the issue, it opens a new one only for a new finding.
- If a source does not answer, the run fails and the issue stays as it is.

**How to run it by hand:**

- Use **Actions → Bocker upstream check → Run workflow**. The report is in the summary of the run. Select `issue` to update the issue too.
- On your machine, run `make tools`, then `python3 scripts/check_upstreams.py`. It only prints the report.
- `uv run pytest tests/scripts/test_check_upstreams.py` tests the script and the workflow.

**Limits:**

- GitHub runs a schedule only from the default branch. In a public repository, it stops the schedule after 60 days without activity. Then enable the workflow again in the Actions tab.
- It does not know if Bocker can reach a flaw. For a flaw in a crate, check the features and the functions that youki uses.
- It does not check the Go modules in BuildKit, RootlessKit and vfkit, or the Alpine packages.

To update vfkit, read [Update vfkit](#update-vfkit).

To update Rust, read [Rust version](#rust-version).

**To move to a new BuildKit or RootlessKit release:**

1. In `scripts/buildkit.pins`, change its version and all of its digests together. RootlessKit publishes a `SHA256SUMS` file.
2. Rebuild and boot both VM images.

**youki patches:** `scripts/build-linux.sh` applies six patches to youki 0.8.0.

- `scripts/youki-rootless.patch` is Bocker's own.
- `scripts/youki-proc-mounts.patch` is a fix from youki 0.9.0. Delete it when you move to that version.
- `scripts/youki-state-file.patch` is Bocker's own. It makes youki replace the state file of a container at once. youki 0.9.0 does not have this fix.
- `scripts/youki-exec-user.patch` is Bocker's own. `exec` and health checks need it in a container that runs as another user. youki 0.9.0 does not have this fix.
- `scripts/youki-setgroups.patch` is Bocker's own. Images that start as root and switch to another user need it, and so does `--group-add`. youki 0.9.0 does not have this fix.
- `scripts/youki-terminal-newlines.patch` is Bocker's own. Without it, the output of `run -it` moves right with each line. youki 0.9.0 does not have this fix.

**The VM image must match the commit of the npm publish:** the image contains Bocker itself. Thus a VM image run from before a change to Bocker's code has an older Bocker.

- `scripts/check_vm_inputs.sh` (in the root folder) compares the commit of the VM image run with the commit of the npm publish. It stops the publish if a file that goes into the image or its npm packages is different.
- `THIRD_PARTY.md` is one of these files, because each VM package contains its section about the VM image.
- `sh scripts/check_vm_inputs.sh --list` shows these files. Changes to READMEs, changelogs, workflows and the other npm packages are allowed.
- When you add a file to the package, a test fails until the file is in a list. Use the list of the script, or the list of the test.
- `rust-toolchain.toml` and `uv.lock` are also in the list, for the versions of Rust, Zig and cargo-zigbuild. `uv.lock` has the test tools too. Thus an update of pytest also needs a new VM image run. This is intended: the VM image run and the npm publish of a release use the same tools, pytest included.
- `uv run pytest tests/scripts/test_check_vm_inputs.py` tests the script and its step in the workflow.

**One youki for each release:** `Bocker VM image release` compiles youki. `Bocker npm publish` packs the same youki, and does not compile it.

- `scripts/youki-build.sh pack` puts youki, its licences and a list of checksums into one file. The workflow keeps this file as the artifact `youki-<arch>` for 14 days, as long as the VM images.
- `scripts/build-linux.sh` uses the file that `BOCKER_YOUKI_BUILD_PATH` names. Without this variable, it compiles youki.
- The checksums are those of `build-linux.sh`, `licenses.py` and the `youki-*.patch` files. If one of these files is different, the build stops. Then run `Bocker VM image release` again.
- `uv run pytest tests/packages/bocker/test_youki_build.py` tests the script and both workflows.

**To move to a new youki release:**

1. Read its changelog and the [youki advisories](https://github.com/youki-dev/youki/security/advisories). Some security fixes have no advisory.
2. Wait about 30 days after a normal release. Do not wait for a security fix that affects Bocker. Move to that release, or add only the fix as a patch.
3. In `scripts/build-linux.sh`, change the version in the download URL and in `--source`, and the digest.
4. Make the patches fit, and delete each patch that the release contains.
5. Change the version in `THIRD_PARTY.md`, the package `README.md` and `platform_packages.cjs`.
6. Rebuild and boot both VM images. The self-test runs the real youki.

**Alpine pins:** when Alpine removes a pinned version from its mirror, the build fails. To update the pins, run `scripts/build-guest.sh --update-lock x64` and `arm64`.

### Dependabot

[`.github/dependabot.yml`](../.github/dependabot.yml) makes Dependabot open pull requests for new versions. It opens at most one each month for each area, and waits until a version is 30 days old.

| Area | What it updates |
| --- | --- |
| `github-actions` | The actions in `.github/workflows/` |
| `cargo` | Bocker's own crates, in `Cargo.toml` and `Cargo.lock` |
| `uv` | The [Python tools](#python-tools), cargo-zigbuild and Zig, in `uv.lock` |

**Before you merge one of its pull requests:**

1. Add the `run-ci` label. CI does not start by itself.
2. Do not merge between a VM image run and the npm publish of that release. `Cargo.lock` and `uv.lock` go into the VM image, so the publish then stops.
3. If one version in the group breaks the build, comment `@dependabot ignore <name> major version` (or `minor version`). Dependabot then leaves it out.

**What it does not cover:**

- npm. The packages pin each other, and the sync script sets those versions.
- Rust, youki, BuildKit, RootlessKit and vfkit. The [weekly check](#updates-of-the-bundled-programs) reports them.
- The versions of Biome and cargo-deny in the `Makefile`, and the Alpine pins.

**Security updates** do not wait 30 days. They work only while **Dependabot security updates** is on, in the [security settings](https://github.com/sugatoray/bocker/settings/security_analysis).

`uv run pytest tests/scripts/test_dependabot.py` tests the file. GitHub reads it only from the default branch.

### VM image release

`tests/packages/bocker/test_guest_release.py` checks `scripts/guest-release.py` and the release workflow without network access. A local HTTP server replaces the aports archive API, the distfiles mirror and an upstream site. Fake root filesystems hold small apk databases. It checks:

- **The list:** one entry for each origin and version. libseccomp comes from `guest/sources.extra`, and must match `build-linux.sh`.
- **The bundle:**
  - It is reproducible, its checksums are enforced, and it uses a cache.
  - It looks in main, then in community.
  - It uses the mirror, then the upstream site.
- **The asset names and pins.**
- **The workflow:** it runs only by hand, and publishes only a draft, after both images boot. The notes of the draft have the checksums and the npm packages. `Bocker npm publish` accepts only a VM image release run that succeeded.

### Networks

**In `features.rs`,** with no runtime:

- Tests read `network inspect`, and the `networks` map of the container record from `inspect`.
- Tests check that privileged use is refused.
- Tests check that `network connect` and `disconnect` reach a holder that has the container attached, and do not start one.

**In `lifecycle.rs`,** with the fake runtime:

- Compose network tests run here.
- Tests check the generated `resolv.conf` and `hosts` files and their mounts. They cover `--dns`, `--dns-search`, `--dns-option` and `--add-host`: on a network, isolated, with host networking, and from Compose.
- The fake runtime also runs a short-lived process in the joined namespaces, because the holder refuses a `started` PID outside the namespace of the member.

**Network records:**

- Records are in `networks/<name>.json`. They change only under the store lock.
- `src/networks/ipam.rs` chooses the subnet, the gateway and the addresses of containers. `tests/packages/bocker/network_options.rs` has its cases, recorded with Docker.
- Membership is computed from container records. Thus a removed container leaves no stale endpoint.
- Until shared namespaces exist, the `config.json` of a member keeps its own network namespace. Assert that. Change the assertion when the shared-namespace slice lands.

**`tests/packages/bocker/network_holder.rs`** tests the network holder through the hidden `internal-network-request` command. It enters endpoint namespaces with `nsenter --preserve-credentials` and `python3`.

- It needs unprivileged user and network namespaces, but no runtime. It runs on the Cloud host.
- Without `newuidmap`, the holder maps only the user that started it, and denies `setgroups`. Plain `nsenter` fails there.
- `BOCKER_NETWORK_HOLDER_IDLE_MS` makes the idle exit shorter for tests.
- The `Cleanup` guard of each test kills its holder, so a failed test leaves no process. To check, run `pgrep -fa internal-network-holder`.
- It covers `started`: a member is detached when its workload exits, which a pidfd watches.
- It covers the in-place `connect` and `disconnect` requests, with a `python3` server as the workload.
- It covers the default route: `choose_route` in `src/networks/holder.rs` has the rule for `--gw-priority`.
- `src/networks/` has unit tests for these parts:
  - Netlink message layouts and link plans.
  - The generated `resolv.conf` and `hosts` text.
  - The detached start of the holder.

**`tests/packages/bocker/container_networks.rs`** runs whole containers on networks with a Python fake runtime. That runtime needs Python 3.12 or later.

- Before exec, it joins the namespaces that a spec names by path, with `os.setns`, as youki should. Thus the PID that it reports is already a member.
- It runs the command on the host filesystem. Use absolute paths in commands, such as `/usr/bin/python3`.
- It checks:
  - Connectivity, isolation, and names through `127.0.0.11`.
  - Hot-plug, and attachment again after a holder crash.
  - Published ports and Compose service names.
- It checks the outbound TCP of slice B3:
  - A member reaches a test server on the non-loopback address of the host.
  - An `--internal` member gets "unreachable".
  - The way out never reaches another network.
- It makes the same checks for UDP against a host echo server. It also checks that an idle UDP flow closes. `Fixture::command` sets `BOCKER_UDP_FLOW_IDLE_MS=2000` for the holders that it starts.
- Its `Drop` kills workloads and the holder.

**What the outbound tests need:**

- `nft`, on `PATH` or in `/usr/sbin`, `/sbin`, `/usr/bin` or `/bin`. The tests run Bocker with a `PATH` that has no `sbin`.
- `tproxy` and `IP_TRANSPARENT` in the user namespace of the holder, for the UDP relay.
- The holder turns off `br_netfilter` in its own namespace. With it on, every datagram ends as "no port".

**What `status` of the holder reports:**

- `udp_flows`.
- The `dns` servers of each member.
- `"outbound": false`, when the nftables setup failed. The reason is in `<store>/network/holder.log`.

**Variables and requests for DNS tests:**

- `BOCKER_DNS_UPSTREAM=IP:PORT[,...]` sends forwarded queries to a test server.
- The `dns` list of an `attach` request (`IP` or `IP:PORT`) sends them to the servers of that member.
- `BOCKER_HOST_GATEWAY_IP` sets the address that `--add-host NAME:host-gateway` maps to.

**`tests/packages/bocker/shared_namespace.sh BOCKER ALPINE_ARCHIVE`** must run on a Linux machine where youki works. It edits a real bundle to join the namespaces of the holder, and runs youki directly. It prints one result line for each case:

- With `newuidmap`/`newgidmap` hidden, so that `setgroups` is denied.
- With both of them available.

### Registries and OCI archives

**Registry and URL import tests** use loopback HTTP fixtures. The `Routes` fixture in `features.rs` answers fixed request targets and records them. Search and platform tests use it for the v1 search API, catalog pagination and image indexes.

**Registry tests** cover Basic and Bearer authentication, reuse of existing blobs, and publish order.

- They set `DOCKER_CONFIG` to a directory for each test.
- They put fixture `docker-credential-*` scripts first on `PATH`, to cover credential helpers and plaintext Docker config entries.
- They set `BOCKER_CREDENTIAL_STORE=file`, or put a stand-in `secret-tool` first on `PATH`. Do the same in a new test that logs in, or it writes to the keyring of the developer.
- On macOS and Windows, the unit test `the_systems_store_keeps_replaces_and_forgets_a_login` uses the real store, with an entry that it removes again.

**Images with several platforms** are in `src/image/index.rs`. In `images.json`, `tags` still gives each name one image, so that older versions can read the store. `index_tags` and `indexes` add the index of the name and its platforms, and `blobs/` keeps the original bytes of the index, the manifests and the attestations. Ask `Index::whole` or `Index::platforms` for everything that a name has, and `Index::lookup_for` for one platform. `push` and `save` must send the original bytes, because a manifest that is written again has another digest. Remove a single image with `Index::remove_image`, which gives its names and registry digests to the next platform.

**The registry over HTTP** has its own listener, `local_registry/front.rs`, in front of tiny_http. It looks at the first byte of each connection, refuses TLS with an answer that starts with `HTTP/`, and passes the rest to tiny_http over an abstract Unix socket. `http_answers_a_tls_attempt_at_once_and_still_serves_http` tests it. To check it with Docker, time a `docker push` to `bocker registry serve`: it must not wait 10 seconds.

**Manifest list tests** in `local_registry.rs` run against a real `bocker registry serve`:

1. They import one image for each platform from a generated tar.
2. They push the images, and publish a list.
3. They pull a platform back through the list, in a fresh store.

**Local registry tests** cover:

- Uploads, persistence across restarts, dashboard data and tag deletion.
- Garbage collection with shared blobs, OCI indexes, interrupted uploads and corrupt manifests.
- HTTPS, with disposable certificates from the OpenSSL CLI.
- Repository grants, which the OCI API and dashboard must respect.

**Local HTTPS tests** are in `local_https.rs`. No test may change the certificates that the computer trusts:

- They set `BOCKER_TEST_TRUST_ROOT` and `HOME` to temporary folders, and put stand-ins for `sudo`, `certutil` and `update-ca-certificates` on `PATH`. Do the same in a new test that runs `registry https setup --yes`.
- The unit tests for macOS and Windows use a stand-in for `security` and `certutil.exe`.
- The unit test `the_system_accepts_it_for_this_computer_only` asks the verifier of the system, for that one test. On macOS and Windows, it runs with the full CI.

**The registry dashboard:** run `make test-dashboard`. It runs `tests/packages/bocker/registry_dashboard.py` with Python Playwright and Chromium. It verifies the browser workflow, with read-only access and tag deletion included. See the [package test commands](../src/packages/bocker/README.md#build-and-test).

**Interoperability checks:**

- For a registry, use a disposable authenticated OCI Distribution registry. Verify the pushed image with Skopeo and a fresh Bocker store.
- For OCI changes, run the archive regression suite, and check with Skopeo in both directions. Run the Alpine archive from Skopeo and the archive that Bocker exported with the same engine-free runtime harness.

## npm keywords

[`package-keywords.yml`](package-keywords.yml) is the only file to edit for npm keywords.

- The `shared` list comes first in all 14 manifests.
- Each entry under `packages` adds terms for one exact npm package name.
- For each package, do not repeat a term in the two lists.

To change the keywords:

1. Run `npm ci` at the repository root. This is necessary after you clone, or when the lockfile changes.
2. Edit the YAML file.
3. Run `npm run keywords:sync` and `npm run keywords:check`.
4. Commit the YAML file and the updated manifests together.

The [private root package](../package.json) supplies these commands:

| Command | Purpose |
| --- | --- |
| `npm run keywords:sync` | Update the keyword arrays in the launcher and companion manifests. |
| `npm run keywords:check` | Report stale keywords without writing files. |
| `npm run packages:sync` | Sync platform metadata, licences and keywords together. |
| `npm run packages:check` | Check platform metadata, licences and keywords. |
| `npm test` | Run keyword, platform, BuildKit, publishing, version, banner and CLI tour tests. |

## Banners

The README of each npm package starts with a banner. The root README shows the banner of the launcher.

To update the banners:

1. Edit a source file in [`docs/banner/`](../src/packages/bocker/docs/banner/). The table below shows which one.
2. Run `npm run banner:png` at the repository root. It draws only the images that changed.
3. Look at the new images, then commit the results.

In Claude Code or Codex, [`/update-banners`](../skills/maint/update-banners/SKILL.md) does this from a plain request.

| To change | Edit |
| --- | --- |
| The launcher's text | [`config.yaml`](../src/packages/bocker/docs/banner/config.yaml) |
| The 13 companion packages' text | [`platform-packages.yaml`](../src/packages/bocker/docs/banner/platform-packages.yaml), where similar packages share a group |
| The layout of every banner | [`banner-template.html`](../src/packages/bocker/docs/banner/banner-template.html) |
| The colours of every banner | `theme` in `config.yaml`, an id from [`themes.json`](../src/packages/bocker/docs/banner/themes.json). Lights Out, Lights Out Green, Lights Out Mint, Evergreen and Panes match the themes of `bocker ui`, and the last two also have their own backgrounds and shapes in the template. The mark and the name keep the same shape in all five. |

The build needs network access for Google Fonts. Do this setup once on each machine:

```sh
npm ci
npm install -g playwright
npx playwright install chromium
```

- Names, licences, most file lists and the version of the launcher come from each `package.json`.
- After a version bump, rebuild the banners. Only the banner of the launcher shows the version.
- A new companion package needs three things:
  - An entry in `platform-packages.yaml`.
  - The same image line at the start of its README as the others have.
  - A link and an npm version badge in the “Package guides” tables of the root README.
- `npm run banner:check` and `npm test` fail while a page or PNG is out of date, or a companion package has no banner. The Linux job of `bocker-desktop.yml` runs `npm test`, so the same mistakes fail in CI.
- Do not edit the generated HTML pages by hand. Their in-browser editor is only for trying out words and exporting PNGs. See the [banner guide](../src/packages/bocker/docs/banner/README.md).

## Browser interface

`bocker ui` runs on the user's computer, also on macOS and Windows. It asks the Engine API in the Bocker VM. [The proposal](notes/bocker-ui/PROPOSAL.md) has the threats that it protects against.

| File in `src/packages/bocker/src/` | What it does |
| --- | --- |
| `desktop/ui.rs` | The command: the port, the one-time code and opening the browser |
| `desktop/ui/server.rs` | The checks that every request passes, the key, and the list of the page's files |
| `desktop/ui/api.rs` | The fixed list of actions. It writes each Engine API request itself. |
| `desktop/ui/usage.rs`, `desktop/ui/usage.js` | The CPU and memory of the running containers. The server takes one sample of each, and the page computes the percentages from two |
| `desktop/ui/create.rs`, `desktop/ui/create.js` | The forms for a new volume and a new network |
| `desktop/ui/folders.rs` | The rule for the folders that a container can get |
| `desktop/ui/upstream.rs` | The connection to the Engine API. It never starts the VM. |
| `desktop/ui/app.js` | The page's frame, and `api`, which each section gets |
| `desktop/ui/dashboard.js` | The opening view, and the words and the button for the VM's state |
| `desktop/ui/platform.js` | Opening links and choosing folders, which a desktop app would do in its own way |
| `desktop/ui/shell.rs`, `desktop/ui/shell.js` | The shells that are open, and the one in the VM. `bocker internal-shell` is its other end, in the guest. `panel` in `shell.js` draws both kinds |
| `desktop/ui/container_shell.rs` | The shell in a container, through the `exec` of the Engine API. An engine lets a command go on when its client leaves, so the shell first prints its process ID, and a second command ends it with `kill -HUP` |
| `desktop/ui/terminal.rs`, `desktop/ui/terminal-themes.js`, `desktop/ui/terminal-themes.json`, `desktop/ui/terminal-colors.js` | The terminal's look: the user's `terminal.json`, the menu and the picker, the built-in themes, and the colors of the two that match the page (`match` in `terminal.rs`) |
| `../docs/themes/` | [The design of the themes](../src/packages/bocker/docs/themes/DESIGN.md): `DESIGN.md` for what they share, and one `DESIGN_<theme>.md` for each. After you change a color in `theme.css`, run `npm run themes:docs`, which copies the colors into them. `npm test` fails if they differ. `mockup.html` is the interface with sample data in one file, for design ideas. After you change the interface, run `npm run mockup`. See [Try an idea](../src/packages/bocker/docs/themes/DESIGN.md#try-an-idea). |
| `desktop/ui/theme.css`, `desktop/ui/theme.js` | The themes (`data-look`: Lights Out, Lights Out Green, Lights Out Mint, Evergreen and Panes), each with light and dark colors (`data-theme`), high contrast for all of them (`data-contrast`), the amount of contrast when high contrast is off (`data-tone`), a dimmer light page (`data-dim`, which shares its color mixes with `data-tone`; add a new color token to both lists), and the choices. The registry dashboard shares both files. |
| `desktop/ui/panes.css`, `desktop/ui/keys.js` | The layout of Panes, and its keyboard shortcuts. `keyed` in `dom.js` gives a button its key. |
| `desktop/ui/nav.js` | The list of sections, with its numbers, its icons when it is folded (`data-folded`) and, in Panes, the containers. A new section needs an icon in `ICONS`. The link to the [CLI reference](#cli-tour) is not a section, so it has no number in Panes |
| `desktop/ui/fonts.rs`, `desktop/ui/fonts/` | The fonts of the themes, unchanged from npm. Both pages serve them. |
| `desktop/ui/settings.js` | The dialog behind the gear |
| `desktop/ui/diagnostics.rs`, `desktop/ui/diagnostics.js` | The Diagnostics section. The server gives the facts and the text of `bocker info`. The page hides the personal details (`hidden`). If you add a fact that can have a name or a path, add it there too, and to `part_diagnostics` in `desktop_ui.py` |
| `desktop/ui/xterm/` | xterm.js, unchanged from npm |
| `desktop/ui/dialog.js`, `desktop/ui/dialogs.js` | The parts of a dialog; Run, Pull and confirmations |

The Docker Hub-like sections (Explore and My registry) have their files in `hub/ui/`. `hub/ui/sign-in.js` has the cards of My registry before its images: signing in, a new password, and a registry that doesn't run. `make test-registry` checks them in every theme. The tests have the same names: `desktop_ui.rs`, `desktop_ui.py` and `hub_*.py`.

To add a section:

1. Write a module with `mount(element, api, rest)` that returns a function which cleans up.
2. Add its files to `FILES` in `desktop/ui/server.rs`, and its styles to `desktop/ui/index.html`.
3. Add it to `SECTIONS` in `desktop/ui/app.js`.

Rules:

- Show names, labels and log lines with `textContent`, never as HTML.
- Never pass on a field that the page sends without a check. Add a test in `tests/packages/bocker/desktop_ui.rs` that tries to misuse a new action.
- Links that leave the page get `target="_blank"`. Only `desktop/ui/platform.js` opens windows or picks folders.
- Don't rename or remove the fields that `--json` prints.
- Write the test first. `walk` and `walk_shell` in `desktop_ui.py` use the real server. For a state that is hard to bring about, add a function to `PARTS`, which gives the page stand-in answers.
- Take colors from `desktop/ui/theme.css`, and check a new screen with `readable` in `desktop_ui.py`. It fails on text with too little contrast in any theme, light or dark. The tests of the registry pages use `show_theme` in `themes.py` for the same.
- To add or change a theme, edit its colors in `desktop/ui/theme.css`, the list in `theme.js`, `settings.js` and `local_registry/ui/index.html`, and `LOOKS` in `themes.py`. Give the banners the same one in `themes.json`.
- For a test of code that exists already, break the code and see the test fail.
- Keep the key out of addresses, cookies and command lines.

To update xterm.js, copy these files from the new `@xterm/xterm` and `@xterm/addon-fit` packages: `lib/xterm.mjs`, `css/xterm.css`, `LICENSE` and `lib/addon-fit.mjs`. Change the versions in `THIRD_PARTY.md`, and run `make test-ui`. It fails if the new version writes styles in a way that the page's security policy refuses. `desktop/ui/shell.js` redirects the ways that version 6 uses.

To update a font, copy its Latin `.woff2` file from the `@fontsource` or `@fontsource-variable` package that `THIRD_PARTY.md` names, and change the version there.

`tests/packages/bocker/desktop_ui.rs` tries the attacks with raw requests. `machine.rs` tests the VM part and the shell with stand-ins. `make test-ui` checks the page in a browser. To keep pictures of the screens, add `--screenshots FOLDER` to its command.

## CLI tour

[`cli-tour.html`](../src/packages/bocker/docs/cli-tour/cli-tour.html) is a single page that shows real output of the CLI: recorded terminal sessions, and the help of every command. Open the file in a browser, or choose **CLI reference** in `bocker ui`. Do not edit it by hand.

| To change | Edit or run |
| --- | --- |
| The recorded commands | [`sessions.yaml`](../src/packages/bocker/docs/cli-tour/sessions.yaml), then `npm run tour:record -- PATH_TO_BOCKER` |
| The layout | [`template.html`](../src/packages/bocker/docs/cli-tour/template.html), then `npm run tour` |
| The help, after you change a command or an option | `npm run tour:help -- PATH_TO_BOCKER` |

- Run the commands at the repository root, after `npm ci`.
- `npm run tour:record` runs containers. It needs a Linux host that can run Bocker, network access, and free ports 8080 and 8081. It uses a new store, so it does not touch your containers and images.
- `npm run tour:check` and `npm test` fail in these cases:
  - The page does not match the recording or the template.
  - The recorded help lacks a command or option of `src/cli.json`.
- Bocker is compiled with the page (`include_str!` in `desktop/ui/server.rs`), and serves it at `/cli-tour`. Thus:
  - Build Bocker again to see a new page in `bocker ui`.
  - The page is in `files` of `package.json`, because the npm package must build.
  - The page is one of the files that go into the VM image. Record it before you start the VM image release, not after.
- The security policy of `/cli-tour` permits only the `<style>` and the `<script>` of the page, by their hashes. The server calculates the hashes. Do not add a second `<style>` or `<script>`, a `style` attribute, or a file from another website.
- A version bump does not make the page fail. The page shows the versions that it was recorded with. To show a new version, record again.
- See the [CLI tour guide](../src/packages/bocker/docs/cli-tour/README.md).

## npm packaging

This section tells you how to build and check the packages. [`PUBLISH.md`](PUBLISH.md) tells you how to publish them. See also the [native build and license notes](../src/packages/bocker/THIRD_PARTY.md).

### The 14 packages

A release contains 14 npm packages at the same version.

| Packages | Contents | How they are installed |
| --- | --- | --- |
| `@sugatoray-ai/bocker` | The launcher | Installs everywhere |
| `@bocker/linux-x64`, `@bocker/linux-arm64` | The native binaries | With the launcher, on that platform |
| `@bocker/darwin-arm64`, `-darwin-x64` | The client and vfkit | With the launcher, on that platform |
| `-win32-x64`, `-win32-arm64` | `bocker.exe` | With the launcher, on that platform |
| `@bocker/vm-darwin-arm64`, `@bocker/vm-darwin-x64`, `@bocker/vm-win32-arm64`, `@bocker/vm-win32-x64` | The VM images | Only on request |
| `@bocker/buildkit`, and its `-linux-x64` and `-linux-arm64` packages | The unmodified upstream `buildkitd` and `rootlesskit` (about 46 MB and 43 MB packed) | Only on request: `npm install --global @bocker/buildkit` |

- The launcher names its six platform packages as exact-version `optionalDependencies`.
- The launcher does not depend on the BuildKit packages, so ordinary installs stay small. `buildctl` is not included, because buildx talks to `buildkitd` itself.
- The VM image release builds all four VM packages before the desktop clients.

### VM images by hand

1. On Linux, build Bocker, youki and BuildKit for both architectures.
2. From the repository root, run `make vm-images`. For one architecture, add `VM_ARCHES=x64` or `VM_ARCHES=arm64`. It uses sudo, because Alpine sets file capabilities and directory ownership. Then it gives the output back to your user.
3. To boot the images as your regular user, run `BOCKER_VM_IMAGE_BUILD="x64 arm64" BOCKER_VM_IMAGE_OUT_PATH="$PWD/src/packages/bocker/dist/guest" uv run pytest tests/packages/bocker/test_guest_image.py`.

### Build steps

Do these steps from the package directory. `PUBLISH.md` refers to their numbers.

1. **Build the Linux binaries.** Run `scripts/build-linux.sh x64` and `scripts/build-linux.sh arm64`.
   - On an x86-64 host, arm64 builds through `cargo-zigbuild`. To get it and Zig, start the build with `uv run --group build`.
   - If you cannot reach `codeload.github.com`, set `BOCKER_YOUKI_ARCHIVE_PATH` (see the package README).
2. **Stage and pack the Linux packages.**
   - First, change the version in `package.json` and run `node scripts/sync-platform-packages.cjs`. This also copies the `LICENSE` and `SECURITY.md` of the repository into the main package and every package folder.
   - Run `node scripts/stage-platform-package.cjs linux-x64` and `linux-arm64`.
   - Run `npm pack ../../platform-packages/bocker-<platform>` for each.
   - Read the [licence rules](#licences) before you change a `license` field.
3. **Build the desktop packages,** with the VM image pins of step 9 set.
   - Windows: run `uv run --group build scripts/build-desktop.sh win32-x64` and `win32-arm64` on any machine. uv supplies cargo-zigbuild.
   - macOS: run `scripts/build-desktop.sh darwin-arm64` and `darwin-x64` on a Mac.
   - Alternatively, take the packages from the artifacts of the `bocker-desktop` workflow.
   - Stage each with `node scripts/stage-platform-package.cjs <platform>`, and then `npm pack` it.
4. **Pack the main package.** Run `npm pack` in the package directory.
   - The prepack check refuses an `os` or `cpu` field. It also refuses platform pins that differ from the version, and a package without `LICENSE` or `SECURITY.md`.
   - Give tarball paths to `npm install` with a `./` or `/` in front. npm reads `dist/x.tgz` as a GitHub repository.
5. **Test the arm64 binary on an x86-64 host.** Run `qemu-aarch64-static native/linux-arm64/bocker --version` (package `qemu-user-static`). youki fails there without binfmt ("failed to seal /proc/self/exe"). The emulator causes this, not the build.
6. **Test the install.**
   - Install the platform tarball and the main tarball together into a temporary npm prefix.
   - Check `bocker --version` and the changed commands.
   - Run the runtime checks with the arm64 binaries on an arm64 host.
7. **Publish the platform packages before the main package,** so that a fresh install finds them. See [Publishing](#publishing).
8. **Build the BuildKit packages.**
   - Run `scripts/fetch-buildkit.sh x64` and `arm64`.
   - Run `node scripts/stage-buildkit-package.cjs main`, `linux-x64` and `linux-arm64`.
   - Run `npm pack ../../platform-packages/bocker-buildkit`, and the same for each `../../platform-packages/bocker-buildkit-linux-<arch>`.
   - Install the `bocker-buildkit` tarball and the platform tarball of the host together into a temporary prefix. Check `buildkitd --version` and `rootlesskit --version`.
   - Publish the two platform packages before `@bocker/buildkit`.
   - Publish all three again with each Bocker version, and for any BuildKit or RootlessKit security release.
9. **Build the VM images.** See [VM image assets](#vm-image-assets).

### VM image assets

VM images are GitHub release assets under the tag `bocker-v<version>`. `bocker machine fetch` looks there. The assets are:

- `bocker-vm-linux-<arch>-<file>`, where the file is `manifest.json`, `SHA256SUMS`, the kernel, `initramfs.gz` or `rootfs.tar.gz`.
- `bocker-vm-sources.tar`: the corresponding sources of every package in the images, and those of libseccomp.
- `bocker-vm-sources.json`.
- A `SHA256SUMS` for all of them.

**To make them on GitHub:**

1. Run the `Bocker VM image release` workflow by hand (Actions, Run workflow). GitHub offers it after it is on the default branch. The workflow does this:
   - It runs `scripts/build-linux.sh`, `scripts/fetch-buildkit.sh` and `scripts/build-guest.sh` for both architectures, each in its own job.
   - It uploads the youki of each architecture as an artifact, for `Bocker npm publish`.
   - It boots both images with `test_guest_image.py`: x64 in one job, arm64 in two that share the checks.
   - While the images boot, another job runs `scripts/guest-release.py list`, `fetch` and `assemble`.
   - It uploads the assets as an artifact.
   - Its summary shows the run ID to copy for `Bocker npm publish`, the inputs of the run and the VM image pins.
   - It stages and packs the four VM image packages into the `bocker-vm-npm` artifact.
2. Wait until the whole run succeeds, then check the assets. The run uploads them before its boot tests end, so do not use the assets of a failed run. `Bocker npm publish` refuses such a run.
3. Run the workflow again with `publish`, to create a draft release. `scripts/release-notes.cjs` writes the list of npm packages in its notes. It takes the version from `package.json`. The summary of the run links to the draft.
4. Do the [acceptance test](UAT.md) on a Mac and on Windows. Then publish the draft on GitHub.
5. Get `BOCKER_VM_IMAGE_SHA256_X64` and `BOCKER_VM_IMAGE_SHA256_ARM64` from the summary of the run, or from `pins.env`.
6. Build the macOS and Windows clients (step 3 above) with these two variables set. The clients then pin these images.

**To make the assets by hand,** run these commands from the package directory:

1. `python3 -I scripts/guest-release.py list dist/sources.json dist/guest/linux-x64/rootfs.tar.gz dist/guest/linux-arm64/rootfs.tar.gz`
2. The same script with `fetch dist/sources.json dist/bocker-vm-sources.tar`.
   - It needs `gitlab.alpinelinux.org` and `distfiles.alpinelinux.org`.
   - It runs each APKBUILD with bash, to read its `source`.
   - It caches downloads in `~/.cache/bocker-guest/sources`.
3. The same script with `assemble dist/guest dist/bocker-vm-sources.tar dist/release`.

**To make the VM packages by hand:**

1. Set `BOCKER_VM_IMAGE_SHA256_X64` and `_ARM64` from `pins.env`.
2. Run `node scripts/stage-vm-package.cjs` with `darwin-arm64`, `darwin-x64`, `win32-x64` and `win32-arm64`.
3. Run `npm pack ../../platform-packages/bocker-vm-<platform>` for each.

**Rules:**

- Publish the VM packages with the platform packages.
- Never make them dependencies of the main package, or a plain install downloads 100 MB. `check-package.cjs` refuses this.
- When `scripts/build-linux.sh` moves to another libseccomp, update `guest/sources.extra`. Give its version, and the aports commit from the `.PKGINFO` of the package.

### Update vfkit

1. Change all three lines of `scripts/vfkit.pins` together.
2. Check the flags of the new release against `src/machine/vfkit.rs`.
3. Check if its proxy passes on the end of input now (`pkg/vf/vsock.go`). Bocker does not need it, but `docker.sock` in the machine folder does.
4. Update `THIRD_PARTY.md`.

### Publishing

[`PUBLISH.md`](PUBLISH.md) has the full procedure. It covers:

- The one-time setup of the npm scopes.
- Which machine builds each of the 14 tarballs.
- The publish order.
- The setup of trusted publishing on npmjs.com and GitHub.

`scripts/publish-npm.cjs` checks the tarballs and publishes them in the correct order:

- By default, it is a dry run.
- With `--publish`, it publishes.
- With `--stage`, it uses the staged publishing of npm, where a maintainer approves each version.

After the first manual publish, the **Bocker npm publish** workflow (`bocker-npm-publish.yml`) publishes each release with npm trusted publishing. `node --test tests/packages/bocker/publish_npm.cjs` tests the script and the workflow.

### Licences

**Which licence each package has:**

- Every package is Apache-2.0, except the VM image packages. Those say `SEE LICENSE IN THIRD_PARTY.md`, because the images hold GPL and other licences.
- Edit only the root `LICENSE`.
- [`notes/LICENSES.md`](notes/LICENSES.md) explains how npm declares licences, and the reason for these values. Read it before you change a `license` field.

**Licence texts:** the build scripts use `scripts/licenses.py` (`rust`, `go`, `zig` and `alpine` commands) to write the licence texts of each binary. The texts go into `native/<platform>/licenses/<binary>/`. Staging refuses a package without them. It also refuses a package over 150 MB.

**Downloads of `licenses.py`:**

- It downloads crate sources, Go modules, SPDX texts and upstream licence files.
- It caches them in `~/.cache/bocker-licenses` (`BOCKER_LICENSES_CACHE_PATH`).
- It retries a 429 or 5xx answer, or a dropped connection, six times. It waits 1, 2, 4, 8, 16 and 32 seconds, or the space-separated seconds in `BOCKER_LICENSES_RETRY_DELAYS`.
- `BOCKER_SPDX_URL`, `BOCKER_GOPROXY`, `BOCKER_GO_SOURCE_URL` and `BOCKER_RUST_SOURCE_URL` point it at mirrors.

The script fails on a crate or module that has no licence file, and no SPDX licence that it can download. Before you release, repair that upstream, or name the licence file that the script should use.

### Security policy

The root [`SECURITY.md`](../SECURITY.md) tells people how to report a vulnerability. The main package and the thirteen companion packages each have a copy, and npm publishes it with the package.

**To change the policy:**

1. Edit only the root `SECURITY.md`.
2. Use full `https://` links. Relative links do not work in the copies.
3. From the repository root, run `npm run packages:sync`.
4. Commit the root file and the copies. `npm run packages:check` fails if a copy is different.

**In a new package:** list `SECURITY.md` in `files` in `package.json`. npm always packs `LICENSE`, but it packs `SECURITY.md` only if `files` lists it. Staging refuses a companion package that does not list it.

**Private reports:** the policy links to the private report form of GitHub. The form works only while **Private vulnerability reporting** is on, in the [security settings](https://github.com/sugatoray/bocker/settings/security_analysis) of the repository. To see its state, run `gh api repos/sugatoray/bocker/private-vulnerability-reporting`.

### Contributing guide

The root [`CONTRIBUTING.md`](../CONTRIBUTING.md) tells users where to report bugs and gaps. Only collaborators can open issues and pull requests, so it sends all other people to [GitHub Discussions](https://github.com/sugatoray/bocker/discussions).

- There is one file, at the root. The packages do not have copies.
- The root README and all 14 package READMEs link to it. In a package README, use the full `https://` link.
- `platform_packages.cjs` fails if one of these links is missing.
- Each release typically has an announcement in Discussions.

## Cloud environment

Claude Code cloud sessions on this repository use the personal **bocker** environment. It has limited network access with 78 allowed hosts, and a setup script that updates Rust.

- [`notes/envs/cloud-environment.md`](notes/envs/cloud-environment.md) explains what it allows and why.
- [`notes/envs/bocker-cloud-env.yml`](notes/envs/bocker-cloud-env.yml) records each host by group, with a description and a justification. Scripts use it to check or rebuild the list.

When you add a host to the environment or remove one, change the YAML file in the same piece of work.

| Command | What it does |
| --- | --- |
| `uv run scripts/check_cloud_env.py [HOSTS]` | Checks the file, and compares it with the hosts of the environment. `HOSTS` is a plain list or the JSON of the environment. |
| `uv run scripts/check_cloud_env.py --list` | Prints the hosts |
| `uv run pytest tests/scripts/test_check_cloud_env.py` | Tests the script |

## Formal verification (research only)

Formal verification is not implemented, and it is not planned for now. [`notes/formal_verification/RESEARCH.md`](notes/formal_verification/RESEARCH.md) records what was examined:

- **Rattle:** a separate language, which does not fit.
- **Charon → Aeneas → Lean:** possible only for a small pure core that moves into its own crate.
- **Kani:** the cheaper first step.

It also lists the functions that are most worth a proof. Read it before you start any verification work. Update it if the situation changes.

## Environment variables

These tables list each `BOCKER_*` variable that the code reads, by the part that reads it.

- When you add a variable, add a row. When you remove one, remove its row.
- To list the names in the tree and compare, run `git grep -ohE '\bBOCKER_[A-Z0-9_]+' | sort -u`.

**Rules for names:**

- A variable that names a file or directory ends in `_PATH`. A `_FILE` at the end becomes `_PATH`. A noun that says what the path holds stays before it: `BOCKER_VFKIT_BINARY_PATH`, `BOCKER_BUILDKIT_CACHE_PATH`.
- These keep their names: `BOCKER_HOME`, the VM socket variables (paths in the VM) and the test-only variables.
- `BOCKER_VM_IMAGE_` starts a variable about the VM image: the files that `bocker machine` gets, checks and boots.
- `BOCKER_VM_` starts a variable about the running VM: `BOCKER_VM_DOCKER_SOCKET`, `BOCKER_VM_BUILDKIT_SOCKET`, `BOCKER_VM_ROOT`.

### Runtime: the `bocker` binary and its npm launcher

| Variable | Purpose |
|---|---|
| `BOCKER_HOME` | Bocker's data and store directory |
| `BOCKER_HOST` | Run commands on a remote Bocker over the command bridge (`unix:///PATH` or `vsock://CID:PORT`) instead of locally. `bocker ui` accepts it only if it names the VM of this computer |
| `BOCKER_MACHINE_DRIVER` | The VM driver (vfkit or WSL); also turns on VM mode on Linux, which the machine tests use |
| `BOCKER_MACHINE_START_TIMEOUT` | Seconds `machine start` waits (vfkit, default 120) |
| `BOCKER_MACHINE_STOP_TIMEOUT` | Seconds `machine stop` waits (vfkit, default 30) |
| `BOCKER_VFKIT_PATH` | Path to `vfkit` (default: beside the executable, then `PATH`) |
| `BOCKER_WSL_PATH` | Path to `wsl.exe` (default: `PATH`, then `%SystemRoot%\System32`) |
| `BOCKER_VM_IMAGE_SOURCE_TYPE` | Where the VM image comes from, such as `npm` for the installed `@bocker/vm-*` package |
| `BOCKER_VM_IMAGE_URL` | Where to download the VM image |
| `BOCKER_VM_IMAGE_SHA256` | Run-time pin of the VM image's `manifest.json`, for builds made without a compiled-in pin |
| `BOCKER_VM_IMAGE_PACKAGE_PATH` | Path to the VM image package; `bin/bocker.cjs` sets it |
| `BOCKER_BUILDKIT_PACKAGE_PATH` | Path to the `@bocker/buildkit` platform package; `bin/bocker.cjs` sets it |
| `BOCKER_BUILDKITD_PATH`, `BOCKER_ROOTLESSKIT_PATH` | Paths to `buildkitd` and `rootlesskit` |
| `BOCKER_SHARES` | Host and VM folder share mappings, for rewriting bind-mount paths in the forwarder and WSL relay |
| `BOCKER_VM_DOCKER_SOCKET`, `BOCKER_VM_BUILDKIT_SOCKET` | The guest's Engine API and BuildKit sockets, for the forwarder and WSL relay |
| `BOCKER_PUBLISH_ADDRESS` | Default listen address for `-p` without an IP, `-P` and Compose `ports` (default loopback) |
| `BOCKER_REGISTRY_PORT` | Port for `registry serve`; `--port` takes precedence |
| `BOCKER_UI_PORT` | Port for `bocker ui`; `--port` takes precedence |
| `BOCKER_UI_TERMINAL_PATH` | File with the terminal's themes, instead of `terminal.json` in the data folder |
| `BOCKER_HOST_GATEWAY_IP` | The address `host-gateway` stands for |
| `BOCKER_CREDENTIAL_STORE` | Where `login` saves passwords: `auto` (the credential store, or the file with a warning) or `file` |
| `BOCKER_CREDENTIALS_FD` | Internal: the guest agent's connection to the client's credential store |
| `BOCKER_DNS_UPSTREAM` | Upstream DNS resolvers, `IP:PORT`, comma-separated |
| `BOCKER_NETWORK_HOLDER_IDLE_MS` | Idle timeout of the network holder process |
| `BOCKER_UDP_FLOW_IDLE_MS` | Idle timeout of UDP flows |
| `BOCKER_SUBUID_PATH`, `BOCKER_SUBGID_PATH` | Replace `/etc/subuid` and `/etc/subgid` |
| `BOCKER_CGROUP_ROOT_PATH` | The mount that Bocker checks for cgroup v2 (default `/sys/fs/cgroup`). For tests |
| `BOCKER_STDIN_KEEPER` | Internal: marks the stdin keeper helper process (`src/containers/execution.rs`) |
| `BOCKER_VM_ROOT` | Read by `guest/init` only: how the guest mounts its root, such as `tmpfs` |

### Build time: compiled into the binary

| Variable | Purpose |
|---|---|
| `BOCKER_VM_IMAGE_SHA256_X64`, `BOCKER_VM_IMAGE_SHA256_ARM64` | VM image pins compiled into the macOS and Windows clients (`option_env!` in `src/machine.rs`); `stage-vm-package.cjs` checks them too |

### Build and packaging scripts

| Variable | Read by | Purpose |
|---|---|---|
| `BOCKER_PACKAGE_ROOT_PATH` | build, fetch and stage scripts | Replaces the package directory (mostly for tests) |
| `BOCKER_PACKAGE_SIZE_LIMIT` | `platform-packages.cjs` | Replaces the 150 MB package size limit |
| `BOCKER_YOUKI_ARCHIVE_PATH` | `build-linux.sh` | A local copy of the youki source archive |
| `BOCKER_YOUKI_BUILD_PATH` | `build-linux.sh` | A youki that `youki-build.sh pack` packed, instead of compiling it |
| `BOCKER_LIBSECCOMP_SYSROOT_PATH` | `build-linux.sh` | A local libseccomp sysroot instead of Alpine's packages |
| `BOCKER_VFKIT_BINARY_PATH`, `BOCKER_VFKIT_LICENSE_PATH` | `fetch-vfkit.sh` | Local copies instead of downloads |
| `BOCKER_VFKIT_CACHE_PATH` | `fetch-vfkit.sh` | Download cache (default `~/.cache/bocker-vfkit`) |
| `BOCKER_VFKIT_PINS_PATH` | `fetch-vfkit.sh` | Another pins file (tests) |
| `BOCKER_BUILDKIT_ARCHIVE_PATH`, `BOCKER_BUILDKIT_LICENSE_PATH`, `BOCKER_BUILDKIT_SOURCE_PATH` | `fetch-buildkit.sh` | Local copies instead of downloads |
| `BOCKER_ROOTLESSKIT_ARCHIVE_PATH`, `BOCKER_ROOTLESSKIT_LICENSE_PATH` | `fetch-buildkit.sh` | Local copies instead of downloads |
| `BOCKER_BUILDKIT_CACHE_PATH` | `fetch-buildkit.sh` | Download cache (default `~/.cache/bocker-buildkit`) |
| `BOCKER_BUILDKIT_PINS_PATH` | `fetch-buildkit.sh` | Another pins file (tests) |
| `BOCKER_VM_IMAGE_CACHE_PATH` | `build-guest.sh` | Alpine package cache (default `~/.cache/bocker-guest`) |
| `BOCKER_VM_IMAGE_OUT_PATH` | `build-guest.sh`, `stage-vm-package.cjs`, `test_guest_image.py` | VM image output directory (default `dist/guest`) |
| `BOCKER_LICENSES_PY_PATH` | build and fetch scripts | Another `licenses.py` (tests) |
| `BOCKER_LICENSES_CACHE_PATH` | `licenses.py` | Download cache (default `~/.cache/bocker-licenses`) |
| `BOCKER_SPDX_URL`, `BOCKER_GOPROXY`, `BOCKER_GO_SOURCE_URL`, `BOCKER_RUST_SOURCE_URL` | `licenses.py` | Other servers for licence texts |
| `BOCKER_SOURCES_CACHE_PATH` | `guest-release.py` | Source bundle cache (default `~/.cache/bocker-guest/sources`) |
| `BOCKER_APORTS_URL`, `BOCKER_DISTFILES_URL` | `guest-release.py` | Other servers in place of Alpine's (tests) |

### Tests

| Variable | Purpose |
|---|---|
| `BOCKER_CLIENT_BINARY` | Run the machine suite with a client-only binary on the host side |
| `BOCKER_VM_IMAGE_BUILD` | `test_guest_image.py`: build and boot real images (`"x64 arm64"`) |
| `BOCKER_VM_IMAGE_CHECKS` | `test_guest_image.py`: the part of the guest self-test to run (`all`, `containers` or `services`; default `all`) |
| `BOCKER_WRITE_CLI_SCHEMA` | Rewrite the committed `src/cli.json` |
| `BOCKER_TEST_DOCKER` | The `docker` CLI the Engine API tests use |
| `BOCKER_TEST_FREEZER` | `snapshot.sh`: also run the cgroup freezer checks |
| `BOCKER_TEST_TRUST_ROOT` | A folder in place of `/`, for the system's certificates on Linux that `registry https` changes |
| `BOCKER_TEST_PTS` | Pass a pseudo-terminal path to a lifecycle test's workload |

The search also finds names that are not variables:

- `BOCKER_VM_IMAGE_` and `BOCKER_VM_IMAGE_SHA256_` are prefixes in filters.
- `BOCKER_VERSION` is an argument name in the usage text of `guest-archive.py`.
- `BOCKER_RELEASE_TAG` is a line that `guest-release.py assemble` prints into `pins.env`.
