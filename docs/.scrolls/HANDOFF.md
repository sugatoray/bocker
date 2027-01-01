# HANDOFF.md — Change of Guard

## Current state · 2 January 2027

**0.36.0 is live** on npm for all 14 packages, with provenance, and on [GitHub](https://github.com/sugatoray/bocker/releases/tag/bocker-v0.36.0) for the VM images, all from commit `7ef4319`. The stack #280, #282, #284, #286, #289, #291 and the release [#294](https://github.com/sugatoray/bocker/pull/294) are merged. A problem in it needs 0.37.0.

**Mac acceptance test:** the [Mac script](../../scripts/uat_mac.sh) passed from start to end with 0.36.0 from npm, after the release, on an Apple M3 Max with macOS 15.6.1 and Node.js 26.15.1. It covered steps 3 to 20 and 24 of the [guide](../../meta/UAT.md) with a new VM, and all 23 results were `PASS`. The first start took 3.2 seconds.

**0.37.0 is merged, and not published yet.** All 13 pull requests, #293 to [#378](https://github.com/sugatoray/bocker/pull/378), are squashed into `master` at `0dc0207`, which has exactly the files of the tested commit `d3be8bb`. The CI and a VM image run passed on that commit, but the run made no draft release. So the VM images need a run on `master` with the draft, and then the npm packages. The user starts both.

**0.38.0 is prepared on top of it, and not published.** Each pull request has the one before it as its base: #343, #337, #341, #347, #349, #351, #308, #313, #318, #323, #328, #340, #345, #307, #400, and last the release. They began on #335, without #367 and #378, so each conflicts in the changelogs, `PLAN.md`, `MAINTAINERS.md` and the CLI tour. The user squashes the stack. Each branch needs an update after the squash before it: see the last lesson in [WISDOM](WISDOM.md). The release branch contains 0.37.0 and every pull request of 0.38.0, so one CI run on it covers all.

**What 0.38.0 brings:** items 38.1 to 38.11 of the roadmap: namespaces and kernel settings, devices, `--volumes-from`, log drivers and limits, more network options, heredocs and more of `COPY`, `ADD` and `build`, Docker's table for `images`, and a container's end that is recorded also when its client was killed. **What can break builds and scripts** is first in the changelog again. The most important one is `.dockerignore`: a pattern without `**/` is for the top folder only, so a file with secrets in a subfolder can get into an image.

**What 0.37.0 brings:** the everyday commands of Docker parity, items 37.1 to 37.8 of the [roadmap](../../meta/notes/cli/ROADMAP.md): all options of `exec` and `logs`, more of `run` and `create`, templates as in Docker, Docker's exit statuses, IDs from `run -d` and `create`, and names of two words. Several `label` filters must all match, so `docker compose exec` no longer enters the container of another service. In `bocker ui`: the CLI reference, the version, Diagnostics, and a start with `BOCKER_HOST` set. In the repository: a Git hook that checks the formatting.

**What can break scripts** is first in the changelog, with the mark **Breaking**: exit statuses, the ID from `run -d` and `create`, `-h` after `run` as the host name, Ctrl+C in a plain `run`, which waits for the container, and the refusal of `-it` without a terminal.

**Docker parity, from 0.38.0:** [`meta/notes/cli/`](../../meta/notes/cli/README.md) has the gaps, the roadmap and the user's answers. Four questions are open (H5, H6, H7, and H10 after 0.38.0). Separate sessions build the items.

**CLI reference and Diagnostics:** the user chose a new tab with the page's own look for the reference. `npm run tour` still builds the page on its own, and it goes into the VM image. The user asked for the version and Diagnostics. Hiding personal details by default, the facts before `bocker info` and the note about an older VM were added as suggestions. Neither was checked on a Mac or on Windows.

## Verification of 0.38.0

- **Release branch on Linux.** The release build prints `bocker 0.38.0`. 888 Rust tests of the engine build passed as a regular user in a Cloud session (one more is ignored). 67 unit tests of the client, 153 npm and 343 Python tests passed. The four that build or boot a VM image were skipped. Clippy for both builds, the formatters, Biome, and the browser checks of `bocker ui` in Chromium passed.
- **Acceptance step 30.** All of its Mac commands ran on Linux with the real youki, and gave what the guide expects. The Windows commands of step 27 were not run.
- **Banners and CLI tour.** The launcher's banner was drawn again, and the tour was recorded with real containers.
- **Not run on this commit:** `cargo deny`, hosted CI, the VM images, macOS and Windows.

## Verification of 0.37.0

- **Release branch on Linux.** The build prints `bocker 0.37.0`. 774 of 775 Rust tests of the engine build passed as a regular user in a Cloud session (one more is ignored). `events_follow_a_running_containers_networks` failed, and then passed in 4 of 5 repeats: it fails at random, and item 38.9 repairs it. 67 unit tests of the client, 153 npm and 343 Python tests passed. The four that build or boot a VM image were skipped. Clippy for both builds, the formatters and Biome passed.
- **Acceptance step 29.** All of its Mac commands ran on Linux with the real youki, and gave what the guide expects. The Windows commands were not run. Its blocks for labels and `docker compose` ran on Linux with and without the fix of #378: without it, `exec api` entered the container of `db`.
- **Banners and CLI tour.** Only the launcher's banner shows a version, and it was drawn again. The tour was recorded with real containers and youki 0.8.0. Three statuses in `sessions.yaml` changed with item 37.6.
- **Not run on this commit:** the browser checks, `cargo deny`, hosted CI, the VM images, macOS and Windows. The hosted run on #330 passed on macOS and Windows, and failed in WebKit, which #330 then fixed.

## Left to test on real computers

Nothing of 0.37.0 or 0.38.0 was tried on a real Mac or Windows computer. The steps are in the [guide](../../meta/UAT.md).

1. **Mac:** the script again with 0.37.0 (steps 3 to 20, and 24), and step 29 (Docker parity, new). For 0.38.0 also step 30 (builds and more of `run`).
2. **Mac, still open from 0.36.0:** steps 21 to 23 (a restart of the Mac, sleep, a day of use), step 25, step 26 (`bocker ui`, now also with the CLI reference and Diagnostics), step 27 (the keychain), step 28 (`registry https`), an upgrade of an existing VM, and an Intel Mac.
3. **Windows with WSL2:** all steps. The new ones are 26 (0.37.0) and 27 (0.38.0). Steps 24 and 25 are from 0.36.0.

## VM shell after an update

On the user's Mac, the VM shell of 0.35.0 showed `unrecognized subcommand 'internal-shell'`, because the VM still ran an older Bocker. `desktop/ui/shell.rs` now asks the guest first and says how to update the VM ([#284](https://github.com/sugatoray/bocker/pull/284)). The user hasn't confirmed yet that a restart of the VM fixes it there.

## Themes

The user picked three of five [mockups](https://claude.ai/artifact/SRdcEuSAYvTotwaEUGoA6S) as themes of `bocker ui`, the registry dashboard and the banners: Lights Out (the default), Evergreen (the old look) and Panes. Then they asked for a fourth, Lights Out Green: Lights Out with the lime green of Evergreen. A fifth, Lights Out Mint, has a soft mint green. The user wants freedom of choice without a jolt: the logo `[_]` (bright, with dark ink, also on light pages) and the name have the same shape, size and place in every theme, and each theme has one color family for light and dark. The page fades when the user switches. High contrast is a switch for every theme (`data-contrast`); the browser checks hold its text to 7:1 and its lines to 3:1. A slider sets the amount of contrast with high contrast off (`data-tone`) or on. It used to turn high contrast on, which the user reported as a bug, so it must never move that switch. After a design review of the VM shell, the user chose one of three options: the shell matches the page (`Match the app`), with `Always dark` as a second choice. `terminal-colors.js` reads the tokens, and for `Always dark` sets `data-theme` to dark for a moment to read them. The user also asked for a menu that folds (`nav.js`, `data-folded`). Another slider dims the light page (`data-dim`, `--dim`): `:root` keeps the theme's colors as `--lit-*` and `body` mixes them with the text's color, so a new color token must be added to both lists. Filled controls go toward the theme's `--shade` (the logo toward `--brand-shade`), not toward gray, which looks dull; `check_brightness` holds them to the page's own drop in lightness. The look and the reasons for it are in `src/packages/bocker/docs/themes/DESIGN.md` and a `DESIGN_<theme>.md` for each theme. The user builds new designs step by step on `docs/themes/mockup.html` (the real interface with sample data; ideas go in `mockup/ideas.css` and `ideas.js`; `npm run mockup` rebuilds it, which every change to the interface needs). The user asked for Red/Green TDD: the last two sliders were written before their checks, so each theme feature was then taken out once to see its check fail, and the missing checks were added. The README images stay in Lights Out. Panes adds keyboard shortcuts, the containers beside every section and the command for a terminal. A Mac is not checked.

## The sign-in of My registry

The user found the old sign-in card off. From [mockups](https://claude.ai/artifact/UvV8DqK3k4FKyjoZbxieVj) they chose a centered card, help under the button that opens beside the form, a setting that moves it (corner of the card, top of the page), and a password reset inside the card. All of it is in the stack for 0.36.0, test first. `bocker registry user password` is new, so a VM from before 0.36.0 can't reset a password from the page, which then says how to update the VM. That message has a unit test but was not seen on a Mac. The registry's own dashboard (`bocker registry serve`) still has its older sign-in.

## Logins in the credential store

The user asked where passwords are kept, and chose "Both, keychain first": this, then optional HTTPS on localhost in a PR of its own, stacked on this one. `src/credentials.rs` holds it. It was tried with the real GNOME Keyring on Linux and through the stand-in VM. The macOS and Windows code only type-checks here; its unit test runs on CI. Still to do on a Mac: UAT step 27, and whether the keychain asks again after an update, which is likely because the binary has no Apple developer signature.

## HTTPS on localhost

The second of the two PRs from "Both, keychain first". `src/local_https/` holds it. Tried in the cloud container with its real `update-ca-certificates`, NSS databases, curl and Chrome: a warning before `setup`, none after it, and a warning again after `remove`. The commands for `security` and `certutil.exe` ran only as stand-ins. Still to do: UAT step 28 on a Mac and 25 on Windows. Never run `setup` on the user's computer for them.

## Other open work

- Keep the native acceptance tickets in [PLAN](PLAN.md) open until the user confirms the results. Windows console input, Docker tools through WSL2 and Windows on Arm still need native checks.
- Check the Linux arm64 build on hardware, rootless BuildKit on a cgroup v2 host and socket activation on a host with user systemd.
- Review youki 0.9.0 and RootlessKit 3.x together for a later VM build. The maintainer handles `gh actions-lock`. Decisions remain open on the cargo-deny exceptions and using BuildKit for `bocker build`.
- ECR Public rate limits prevented verification of its layer CDN. Regional endpoints for Kubernetes and MCR can vary. Keep the cloud environment and its YAML in sync when adding hosts.
