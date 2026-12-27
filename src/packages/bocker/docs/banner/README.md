# Bocker banner

The image at the top of the Bocker READMEs, and the page it is made from. It follows the [aiskills banner](https://github.com/sugatoray/aiskills/tree/master/src/packages/aiskills/docs/banner). Nothing here ships in the npm package.

| File | What it is |
| --- | --- |
| [`config.yaml`](config.yaml) | The text: badges, tagline, install commands, terminal demo and features. Start here. |
| [`banner-template.html`](banner-template.html) | The layout, styles and in-browser editor. |
| [`themes.json`](themes.json) | The colour themes. |
| [`bocker-banner.html`](bocker-banner.html) | The generated 1280 × 640 page. Don't edit it by hand. |
| [`banner_2x.png`](banner_2x.png) | The generated 2560 × 1280 image. |

## Rebuild it

Run these at the repository root, after `npm ci`.

| Command | What it does |
| --- | --- |
| `npm run banner:png` | Rebuild the page and the PNG. Needs Playwright with Chromium, and network access for Google Fonts. |
| `npm run banner` | Rebuild only the page. |
| `npm run banner:check` | Report an out-of-date page or PNG without writing files. |

The version, Node.js requirement, licence, package name and repository come from the package's `package.json`, so rebuild after a version bump. Copy terminal output from the real CLI.

## Edit it in the browser

Open `bocker-banner.html` and click **Edit** to change any outlined text. **Save** keeps the edits in that browser, and **Save HTML** downloads a copy with them. You can also preview the themes, switch the background and text colour, and export PNGs at 1x, 2x or 4x. The export loads a library from jsDelivr, so it needs network access. Put lasting changes in `config.yaml`.
