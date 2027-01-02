# HANDOFF.md — Change of Guard

## Current state · 2 January 2027

**0.39.0 is live** on npm for all 14 packages, with provenance, and on [GitHub](https://github.com/sugatoray/bocker/releases/tag/bocker-v0.39.0) for the VM images, all from commit `fd521fa`, with exactly the files that passed the hosted runs. On the user's Mac, steps 3 to 14, 16 to 20, 22 (sleep), 24, 29 and 30 passed. Step 15 failed. Step 31 has not run with it.

**Step 15 failed with 0.39.0 because of the Mac script, not because of Bocker.** `compose ps` shows only running containers since 0.39.0, as in Docker, and the script still looked for two stopped ones in its output. The log shows that the rest of the step worked. The script now uses `compose ps -a`. Its new step 15 passed on Linux with 0.39.0 and 0.40.0, and has not run on a Mac.

**0.38.0 is live** on npm for all 14 packages, with provenance, and on [GitHub](https://github.com/sugatoray/bocker/releases/tag/bocker-v0.38.0) for the VM images, all from commit `18a9166`. On the user's Mac, the first run of the scripted acceptance test failed at step 5 and passed the rest. The second run passed completely.

**Step 5 failed in the first of the two runs of 0.38.0.** The first pull after the VM started gave `failed to lookup address information: Try again`, after 5 seconds. Likely cause: `guest/init` asked for an address (`udhcpc`) in the background, and the agent answered before the VM had a DNS server. The published x64 image does this under QEMU when DHCP is slow. This part of `init` is unchanged since 0.30.0, so 0.39.0 has the fault too. 0.40.0 has the fix (#423): the agent waits for the file `/run/bocker-guest/network`. It was not tried on a Mac.

**0.40.0 is prepared, and not published.** Each pull request has the one before it as its base: #423, #359, #366, #377, #388, #392, #380, #390, #402, #361, #369, #384, #404, #425, and last the release, [#428](https://github.com/sugatoray/bocker/pull/428). They are in one straight line on `master`, so one CI run on the release covers all of them. After the merge, the user runs **Bocker VM image release** on `master` with the draft release, and then **Bocker npm publish** with the ID of that run, as in [PUBLISH](../../meta/PUBLISH.md#running-it).

**Next:** the roadmap ends with 0.40.0. Left of it is 40.10 (youki 0.9.0 and RootlessKit 3.x), not before 21 January 2027, so it moved to 0.41.0.

**Mac acceptance test:** the [Mac script](../../scripts/uat_mac.sh) passed completely with 0.37.0 from npm, and in the second of two runs with 0.38.0 from npm. The first failed at step 5 only (above). With 0.39.0, only step 15 failed (above). It covers steps 3 to 20 and 24 of the [guide](../../meta/UAT.md) with a new VM, on an Apple M3 Max with macOS 15.6.1 and Node.js 26.15.1.

**What 0.40.0 brings:** items 40.1 to 40.14 of the roadmap, except 40.10. Files of an image have their owners, in containers, builds and volumes. All platforms of an image stay under one name. `cp` reaches volumes and files of other users. `top` takes the options of `ps`. The Engine API has `stats`, the newer settings of `create`, several networks for a container, and version 1.50. `bocker ui` has a terminal in a container, CPU and memory, and forms for volumes and networks. **What can break scripts** is first in the changelog: the Engine API refuses settings that Bocker can't use, `load` loads every platform, `manifest inspect LIST MANIFEST` prints the manifest, and `top` shows names and local times.

**What 0.39.0 brings:** items 39.1 to 39.12 of the roadmap, which are about Compose: 68 of Docker's 94 service settings, secrets and configs, `extends` and `include`, several containers for a service, `up --wait`, `watch`, `--dry-run`, and nearly all commands of Docker Compose. It also fixes containers that ignored the signals that the caller of Bocker ignores. **What can break scripts** is first in the changelog: `up` replaces changed containers, `down` leaves orphans, `ps`, `logs` and `config` print what Docker prints, and `attach` returns the exit status of the container.

**What 0.38.0 brings:** items 38.1 to 38.14: more of `run`, images and builds. The most important change is `.dockerignore`: a pattern without `**/` is for the top folder only, so a file with secrets in a subfolder can get into an image.

**What 0.37.0 brings:** items 37.1 to 37.8: the everyday commands, Docker's exit statuses, and IDs and names as in Docker.

**Docker parity:** [`meta/notes/cli/`](../../meta/notes/cli/README.md) has the gaps, the roadmap and the user's answers. Four questions are open (H5, H6, H7, and H10 after 0.38.0). Separate sessions build the items.

**CLI reference and Diagnostics:** the user chose a new tab with the page's own look for the reference. `npm run tour` still builds the page on its own, and it goes into the VM image. The user asked for the version and Diagnostics. Hiding personal details by default, the facts before `bocker info` and the note about an older VM were added as suggestions. Neither was checked on a Mac or on Windows.

## Verification of 0.40.0

- **Release branch on Linux.** The release build prints `bocker 0.40.0`. 1,093 Rust tests of the engine build passed as a regular user in a Cloud session (one more is ignored). 68 unit tests of the client, 153 npm and 353 Python tests passed. The four that build or boot a VM image were skipped. Clippy for both builds, the formatters, Biome, and the browser checks of `bocker ui` in Chromium passed.
- **Acceptance step 32.** Its first three blocks ran on Linux with the real youki and Docker Compose, and gave what the guide expects. The five starts of the VM, the part with `bocker ui` and the Windows commands of step 29 were not run.
- **`workflows.sh`,** which CI runs with Compose projects, passed with the real youki.
- **Banners and CLI tour.** The launcher's banner was drawn again, and the tour was recorded with real containers. It now also shows `images --tree` and `top -o`.
- **Hosted runs.** CI passed on #423, which has only the fix of the VM's start. Nothing has run on this commit: not the desktop CI, the VM images, `cargo deny`, macOS or Windows.

## Verification of 0.39.0

- The [desktop CI](https://github.com/sugatoray/bocker/actions/runs/53256151151), with macOS and Windows, and the [VM image run](https://github.com/sugatoray/bocker/actions/runs/53257503036) passed on `19f8e76`. `master` at `fd521fa` has the same files.
- The Mac commands of acceptance step 31 and `workflows.sh` ran on Linux with the real youki. `the_browser_interface_opens_a_shell_in_the_vfkit_vm` failed once with `process still runs`, and passed in eight more runs; the cause is unknown.
- The test in an editor and the Windows commands of step 28 were not run. `watch` has never run through the VM.

## Left to test on real computers

Nothing was tried on a real Windows computer, and nothing of 0.40.0 on a Mac. On an Apple M3 Max with macOS 15.6.1, steps 3 to 20 and 24 passed with 0.38.0 from npm and, except for step 15, with 0.39.0, steps 29 (Docker parity) and 30 (builds and more of `run`) with 0.38.0 and 0.39.0, and step 22 with 0.39.0, after 40 minutes of sleep. The steps are in the [guide](../../meta/UAT.md).

1. **Mac:** the script again with 0.39.0 or later, step 31 (Compose, from 0.39.0) and step 32 (owners, platforms, the Engine API and `bocker ui`, from 0.40.0).
2. **Mac, still open from 0.36.0:** steps 21 (a restart of the Mac) and 23 (a day of use), which [`uat_mac_more.sh`](../../scripts/uat_mac_more.sh) runs, step 25, step 26 (`bocker ui`, now also with the CLI reference and Diagnostics), step 27 (the keychain), step 28 (`registry https`), an upgrade of an existing VM, and an Intel Mac.
3. **Windows with WSL2:** all steps. The new ones are 26 (0.37.0), 27 (0.38.0), 28 (0.39.0) and 29 (0.40.0). Steps 24 and 25 are from 0.36.0.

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
