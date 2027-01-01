# HANDOFF.md — Change of Guard

## Current state · 1 January 2027

**0.36.0 is live** on npm for all 14 packages, with provenance, and on [GitHub](https://github.com/sugatoray/bocker/releases/tag/bocker-v0.36.0) for the VM images, all from commit `7ef4319`. The stack #280, #282, #284, #286, #289, #291 and the release [#294](https://github.com/sugatoray/bocker/pull/294) are merged. A problem in the release now needs a 0.36.1 or 0.37.0.

**Mac acceptance test:** the [Mac script](../../scripts/uat_mac.sh) passed from start to end with 0.36.0 from npm, after the release, on an Apple M3 Max with macOS 15.6.1 and Node.js 26.15.1. It covered steps 3 to 20 and 24 of the [guide](../../meta/UAT.md) with a new VM, and all 23 results were `PASS`. The first start took 3.2 seconds.

**Docker parity, for 0.37.0 to 0.40.0:** Docker's CLI and Bocker's were compared option by option and by running both. [`meta/notes/cli/`](../../meta/notes/cli/README.md) has the gaps, the [roadmap](../../meta/notes/cli/ROADMAP.md) and the user's answers. Four questions are open (H5, H6, H7, and H10 after 0.38.0). Separate sessions build the items.

**What 0.36.0 brings:** five themes with high contrast and sliders, a VM shell that matches the page, a menu that folds, a new sign-in for My registry with a password reset, logins in the system's credential store, optional HTTPS on localhost, and `bocker build` with mostly empty files and a warning before large copies.

**For 0.37.0:** the Git hook that checks the formatting ([#293](https://github.com/sugatoray/bocker/pull/293)).

**Also for 0.37.0:** the CLI reference in `bocker ui` (branch `claude/project-thread-wo83ng`, on top of #293). The user chose a new tab with the page's own look. `npm run tour` still builds the page on its own. The page no longer loads Google Fonts. It changes files that go into the VM image. A longer menu made the VM shell page scroll, so the menu is tighter in a window up to 800 px high, and scrolls by itself beside the shell.

**Diagnostics, for 0.37.0:** the version beside the name, and a section with a report to copy, on top of the CLI reference (branch `claude/project-thread-u6jeko`). The user asked for both. Hiding personal details by default, the facts before `bocker info` and the note about an older VM were added as suggestions. In Panes, the tenth section has the key 0. Not checked on a Mac or on Windows.

## Verification of 0.36.0

- **Release commit on Linux.** The build prints `bocker 0.36.0`. All 704 Rust tests of the engine build passed (one is ignored), run as a regular user in a Cloud session. All 152 npm and 327 Python tests passed; the four that build or boot a VM image were skipped. The browser checks were not run again, because no interface file changed since the CI run on #291.
- **Banners.** Only the launcher's shows a version, and it was drawn again. All 14 were looked at, and `banner:check` passes.
- **CLI tour.** Recorded with real containers: the 0.36.0 build, and youki 0.8.0 from `@bocker/linux-x64@0.35.0`, which is the same youki.
- **Hosted CI.** The full CI passed on #294, with the same files as the release commit. The [VM image run](https://github.com/sugatoray/bocker/actions/runs/53109202684) built and booted both images, and the [npm run](https://github.com/sugatoray/bocker/actions/runs/53110980042) staged the 14 packages.
- **After the release.** All 14 packages are `latest` on npm with provenance. The macOS clients on npm have the checksums of the released VM images. On Linux, a fresh install from npm ran a container. The user starts CI personally, so don't add `run-ci`.

## Left to test on real computers

1. **Mac:** steps 21 to 23 (a restart of the Mac, sleep, a day of use), step 25, step 26 (`bocker ui`), step 27 (the keychain), step 28 (`registry https`), an upgrade of an existing VM, and an Intel Mac.
2. **Windows with WSL2:** all steps. The new ones are 24 and 25.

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
- Check the Linux arm64 build on hardware, rootless BuildKit on a cgroup v2 host and socket activation on a host with user systemd. The `detach_keys_end_attach_without_a_terminal` test can leave a container and monitor behind.
- Review youki 0.9.0 and RootlessKit 3.x together for a later VM build. The maintainer handles `gh actions-lock`. Decisions remain open on the cargo-deny exceptions and using BuildKit for `bocker build`.
- ECR Public rate limits prevented verification of its layer CDN. Regional endpoints for Kubernetes and MCR can vary. Keep the cloud environment and its YAML in sync when adding hosts.
