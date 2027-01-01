# Bocker banners

The images at the top of the Bocker READMEs, one for the launcher and one for each of the 13 companion packages, and the pages they are made from. They follow the [aiskills banner](https://github.com/sugatoray/aiskills/tree/master/src/packages/aiskills/docs/banner). Nothing here ships in the npm packages; their READMEs load the images from `master`.

| File | What it is |
| --- | --- |
| [`config.yaml`](config.yaml) | The launcher's text: badges, tagline, install commands, terminal demo and features. Start here. |
| [`platform-packages.yaml`](platform-packages.yaml) | The companion packages' text, in groups of similar packages. |
| [`banner-template.html`](banner-template.html) | The layout, styles and in-browser editor. |
| [`themes.json`](themes.json) | The colour themes. The first five match [the themes of Bocker's pages](../themes/DESIGN.md). |
| [`bocker-banner.html`](bocker-banner.html) | The generated 1280 × 640 page. Don't edit it by hand. |
| [`banner_2x.png`](banner_2x.png) | The generated 2560 × 1280 image. |
| [`platform-packages/`](platform-packages) | The generated page and image of each companion package. |

## Rebuild it

An agent can do this for you with [`/update-banners`](../../../../../skills/maint/update-banners/SKILL.md).

Run these at the repository root, after `npm ci`.

| Command | What it does |
| --- | --- |
| `npm run banner:png` | Rebuild the pages, and the PNGs that are out of date. Needs Playwright with Chromium, and network access for Google Fonts. |
| `npm run banner` | Rebuild only the pages. |
| `npm run banner:check` | Report an out-of-date page or PNG without writing files. |

The version, Node.js requirement, licence, package name and repository come from the package's `package.json`, so rebuild after a version bump. The companion banners leave the version out, so a bump redraws only the launcher's. A new companion package needs an entry in `platform-packages.yaml`. Copy terminal output from the real CLI.

## Edit it in the browser

Open `bocker-banner.html` and click **Edit** to change any outlined text. **Save** keeps the edits in that browser, and **Save HTML** downloads a copy with them. You can also preview the themes, switch the background and text colour, and export PNGs at 1x, 2x or 4x. The export loads a library from jsDelivr, so it needs network access. Put lasting changes in `config.yaml`.
