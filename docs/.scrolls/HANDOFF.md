# HANDOFF.md — Change of Guard

## Current state · 31 December 2026

**0.35.0 is live** on npm for all 14 packages, with provenance, and on [GitHub](https://github.com/sugatoray/bocker/releases/tag/bocker-v0.35.0) for the VM images, all from commit `89173c7`. Stack #269 and [#275](https://github.com/sugatoray/bocker/pull/275) are merged. A problem in the release now needs a 0.35.1 or 0.36.0.

**Mac acceptance test:** the [Mac script](../../scripts/uat_mac.sh) passed from start to end with 0.35.0 from npm, on an Apple M3 Max with macOS 15.6.1 and Node.js 26.15.1. It covered steps 3 to 20 and 24 of the [guide](../../meta/UAT.md) with a new VM, and all 23 results were `PASS`. The first start took 3.3 seconds. Step 8 included following a window resize in `run -it`, `exec -it` and `attach`, which 0.33.1 failed.

The stack adds [`bocker ui`](../../src/packages/bocker/README.md#use-the-browser-interface), including the dashboard, Explore, My registry, themes and VM shell. [#230](https://github.com/sugatoray/bocker/pull/230) adds the Mac acceptance script. The release commit [06adcea](https://github.com/sugatoray/bocker/commit/06adceabc4294bbc64ecb28a2e063b98e5a87bff) updates the Rust CLI, 14 npm packages, dependency pins, changelogs, banner, CLI tour and acceptance guide.

## Verification

- **Release commit on Linux.** The engine and client builds both printed `bocker 0.35.0`. Rust unit tests passed in both builds (138 engine, 49 client, one ignored in each). All 142 npm and 206 Python tests passed. Package, banner and tour checks passed. The [CLI tour](../../src/packages/bocker/docs/cli-tour/cli-tour.html) records help and real container sessions with 0.35.0 and youki 0.8.0 from `@bocker/linux-x64@0.34.0`.
- **Hosted CI.** The [successful run](https://github.com/sugatoray/bocker/actions/runs/52956461184) covered [#230](https://github.com/sugatoray/bocker/pull/230) at `0168d2c`, before the bump. All 11 checks passed, including Chromium and WebKit on Linux. Ask before applying `run-ci`.
- **Two earlier failures.** Playwright could receive the events request after the page showed a running engine. The test now waits for each request and closes outstanding streams during teardown. The [Apple silicon stream cleanup timeout](https://github.com/sugatoray/bocker/actions/runs/52953419008/job/163948403523?pr=230#step:7:327) was a real bug on macOS: a read could miss the end of a connection. [#275](https://github.com/sugatoray/bocker/pull/275) fixes it in 0.35.0.

## Left to test in 0.35.0

1. **Mac:** steps 21 to 23 (a restart of the Mac, sleep, a day of use), step 25 (the fixes of 0.34.0), step 26 (`bocker ui`), an upgrade of an existing VM, and an Intel Mac. These need the manual setup in the guide.
2. **Windows with WSL2:** all steps.

## For 0.36.0

`bocker build` copies files with holes, and warns before it reads 1 GB or more from the context. Merge this only after 0.35.0 is live: `master` must stay at the release commit until then. It is not checked on a Mac.

## VM shell after an update

On the user's Mac, the VM shell of 0.35.0 showed `unrecognized subcommand 'internal-shell'`, because the VM still ran an older Bocker. The published 0.35.0 VM image has the command. `desktop/ui/shell.rs` now asks the guest first and says how to update the VM. For 0.36.0, in [#284](https://github.com/sugatoray/bocker/pull/284). The user hasn't confirmed yet that a restart of the VM fixes it there.

## Themes

The user picked three of five [mockups](https://claude.ai/artifact/SRdcEuSAYvTotwaEUGoA6S) as themes of `bocker ui`, the registry dashboard and the banners: Lights Out (the default), Evergreen (the old look) and Panes. Then they asked for a fourth, Lights Out Green: Lights Out with the lime green of Evergreen. A fifth, Lights Out Mint, has a soft mint green. The user wants freedom of choice without a jolt: the logo `[_]` (bright, with dark ink, also on light pages) and the name have the same shape, size and place in every theme, and each theme has one color family for light and dark. The page fades when the user switches. High contrast is a switch for every theme (`data-contrast`); the browser checks hold its text to 7:1 and its lines to 3:1. A slider sets the amount of contrast with high contrast off (`data-tone`) or on. It used to turn high contrast on, which the user reported as a bug, so it must never move that switch. After a design review of the VM shell, the user chose one of three options: the shell matches the page (`Match the app`), with `Always dark` as a second choice. `terminal-colors.js` reads the tokens, and for `Always dark` sets `data-theme` to dark for a moment to read them. The user also asked for a menu that folds (`nav.js`, `data-folded`). Another slider dims the light page (`data-dim`, `--dim`): `:root` keeps the theme's colors as `--lit-*` and `body` mixes them with the text's color, so a new color token must be added to both lists. Filled controls go toward the theme's `--shade` (the logo toward `--brand-shade`), not toward gray, which looks dull; `check_brightness` holds them to the page's own drop in lightness. The look and the reasons for it are in `src/packages/bocker/docs/themes/DESIGN.md` and a `DESIGN_<theme>.md` for each theme. The user builds new designs step by step on `docs/themes/mockup.html` (the real interface with sample data; ideas go in `mockup/ideas.css` and `ideas.js`; `npm run mockup` rebuilds it, which every change to the interface needs). The user asked for Red/Green TDD: the last two sliders were written before their checks, so each theme feature was then taken out once to see its check fail, and the missing checks were added. The README images stay in Lights Out. Panes adds keyboard shortcuts, the containers beside every section and the command for a terminal. For 0.36.0, on top of [#284](https://github.com/sugatoray/bocker/pull/284). The browser checks passed in Chromium on Linux. WebKit and a Mac are not checked.

## The sign-in of My registry

The user found the old sign-in card off. From [mockups](https://claude.ai/artifact/UvV8DqK3k4FKyjoZbxieVj) they chose a centered card, help under the button that opens beside the form, a setting that moves it (corner of the card, top of the page), and a password reset inside the card. All of it is in the stack for 0.36.0, test first. `bocker registry user password` is new, so a VM from before 0.36.0 can't reset a password from the page, which then says how to update the VM. That message has a unit test but was not seen on a Mac. The registry's own dashboard (`bocker registry serve`) still has its older sign-in.

## Logins in the credential store

The user asked where passwords are kept, and chose "Both, keychain first": this, then optional HTTPS on localhost in a PR of its own, stacked on this one. `src/credentials.rs` holds it. It was tried with the real GNOME Keyring on Linux and through the stand-in VM. The macOS and Windows code only type-checks here; its unit test runs on CI. Still to do on a Mac: UAT step 27, and whether the keychain asks again after an update, which is likely because the binary has no Apple developer signature.

## HTTPS on localhost

The second of the two PRs from "Both, keychain first". `src/local_https/` holds it. Tried in the cloud container with its real `update-ca-certificates`, NSS databases, curl and Chrome: a warning before `setup`, none after it, and a warning again after `remove`. The commands for `security` and `certutil.exe` ran only as stand-ins. Still to do: UAT step 28 on a Mac and 25 on Windows. Never run `setup` on the user's computer for them.

## Other open work

- Keep the native acceptance tickets in [PLAN](PLAN.md) open until the user confirms the results. Windows console input, Docker tools through WSL2 and Windows on Arm still need native checks.
- Check the Linux arm64 build on hardware, rootless BuildKit on a cgroup v2 host and socket activation on a host with user systemd. The `detach_keys_end_attach_without_a_terminal` test can leave a container and monitor behind.
- Review youki 0.9.0 and RootlessKit 3.x together for a later VM build. The maintainer handles `gh actions-lock`. Decisions remain open on the cargo-deny exceptions, Engine API TLS, saved exec sessions and using BuildKit for `bocker build`.
- ECR Public rate limits prevented verification of its layer CDN. Regional endpoints for Kubernetes and MCR can vary. Keep the cloud environment and its YAML in sync when adding hosts.
