---
name: update-banners
description: "Updates the README banners of Bocker's npm packages: the launcher's and one for each companion package in src/platform-packages/. Edits the right source file (config.yaml, platform-packages.yaml, themes.json or banner-template.html), rebuilds the HTML pages and PNGs with npm run banner:png, looks at the images that changed and runs the banner tests. Use this whenever the user runs /update-banners, or asks to change a banner's text, badges, terminal demo, colours or layout, to refresh the banners after a version bump, or to add a banner for a new companion package. With --check it only reports what is out of date. Never commits or pushes unless the user asks."
license: Apache-2.0
compatibility: "Node.js 22+ and npm ci at the repository root; Playwright with Chromium and access to Google Fonts to render the PNGs"
disable-model-invocation: true
metadata:
  name: update-banners
  type: skill
  author: sugatoray
  version: "1.0.0"
  source_url: "https://github.com/sugatoray/bocker/tree/master/skills/maint/update-banners"
---

# Updating the README banners

Each npm package's README opens with a banner image. The images are generated from source files in `src/packages/bocker/docs/banner/`, so every change is an edit to a source file and a rebuild. Run everything from the repository root.

## Options

Read these from the invocation text, in any order:

- **The change**, in plain words, such as "change the tagline to …" or "add a badge to the VM images". Without one, rebuild whatever is out of date, for example after a version bump.
- **`--package NAME`**: repeatable. Limits the change to these packages. Accepts the folder (`bocker-linux-x64`), the npm name (`@bocker/linux-x64`) or `bocker` for the launcher. Without it, work out the packages from the request. If it could mean several sets, ask.
- **`--theme ID`**: the colours of every banner, an `id` from `themes.json`.
- **`--check`**: report which files are out of date and stop. Changes nothing.

## Where to edit

| To change | Edit (in `src/packages/bocker/docs/banner/`) |
| --- | --- |
| The launcher's text | `config.yaml` |
| Companion packages' text | `platform-packages.yaml` |
| The colours of every banner | `theme` in `config.yaml` |
| The layout of every banner | `banner-template.html` |

Never edit the generated files: `bocker-banner.html`, `banner_2x.png` and everything in `platform-packages/`.

- For a companion package, its own keys win, then its group's, then `defaults` in `platform-packages.yaml`, then `config.yaml`. Text set on a group applies to all its packages. To change one package, give it its own keys, as `bocker-buildkit` has.
- Some lists are shared through YAML anchors (`&desktop`, `*desktop`), so an edit to one reaches every group that uses it.
- Keep versions out of the companion banners. A version there would redraw every image on each release, and a test refuses it.
- Names, versions, licences and file lists come from each `package.json` through references such as `{package_name}`. Use the reference, not the value.

## Steps

1. With `--check`, run `npm run banner:check`, report the result and stop.
2. Run `npm ci` if `node_modules/` is missing. Run `git status --short` and leave changes you did not make alone.
3. Edit the source file. Take terminal output from the real CLI. If you can't run the command, take it from the source code and tell the user which lines were not run.
4. Rebuild:

   ```
   npm run banner:png
   ```

   It prints each file it writes and redraws only the images that changed.
5. Open every PNG it wrote and look at it. When a group changed, look at each package's image, because names differ in length. Check for a lone feature on a second row, awkward line breaks and text that no longer matches the package.
6. Run the tests:

   ```
   npm run banner:check
   node --test tests/packages/bocker/create_banner.cjs
   ```

7. Show the user the images, and list the source files and packages that changed. For a visible change, add a line to the changelogs under `[Unreleased]`. Commit or push only when the user asks, with the sources and the generated files together.

## A new companion package

1. Add its folder to a group in `platform-packages.yaml`, or add a group. Add its host to `hosts` if it is new.
2. Make this the first line of its README, followed by an empty line and the title:

   ```
   ![NPM_NAME](https://raw.githubusercontent.com/sugatoray/bocker/master/src/packages/bocker/docs/banner/platform-packages/FOLDER_2x.png)
   ```

3. Continue from step 4 above.

## When the rebuild stops

| Message | What to do |
| --- | --- |
| `text is too wide in .left` or `.term-body` | Shorten the text. A terminal line has room for about 50 characters. |
| `font … did not load` | The machine can't reach Google Fonts. Don't work around it: the image would use the wrong fonts. |
| `--png needs Playwright` | With the user's agreement, run `npm install -g playwright` and `npx playwright install chromium`. |
| `platform-packages.yaml has no banner for: …` | Add the package, as above. |
| `unknown theme: …` | Use an `id` from `themes.json`. |

After a stop, the HTML pages may be newer than the PNGs. Fix the cause and rebuild before you finish.

## Caveats

- The package READMEs load their images from `master`, so a change shows there and on npmjs.com only after it is merged. Older versions on npm show the new image too.
- Edits made in a banner page's in-browser editor stay in that browser. Put lasting changes in the source files.

See [assets/EXAMPLES.md](assets/EXAMPLES.md) for worked examples.
