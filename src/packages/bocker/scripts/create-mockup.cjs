'use strict';

// Build docs/themes/mockup.html, a clickable mockup of `bocker ui` in one file.
// It has the real interface from src/desktop/ui/ and src/hub/ui/, and these from
// docs/themes/mockup/: sample data, a strip that switches the theme, and ideas
// that are not in the interface yet. It is a maintainer tool: nothing here ships
// in the npm packages. Run it from the repository root: npm run mockup

const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const esbuild = require('esbuild');

const root = path.resolve(__dirname, '..');
const ui = path.join(root, 'src/desktop/ui');
const hub = path.join(root, 'src/hub/ui');
const parts = path.join(root, 'docs/themes/mockup');
const output = path.join(root, 'docs/themes/mockup.html');
const text = (...names) => fs.readFileSync(path.join(...names), 'utf8');

// The page serves the files of both folders from one place.
const place = (file) => [ui, hub].map((folder) => path.join(folder, file)).find(fs.existsSync);

/** The modules of the interface as one script. */
function script() {
  const folder = fs.mkdtempSync(path.join(os.tmpdir(), 'bocker-mockup-'));
  try {
    for (const source of [ui, hub]) fs.cpSync(source, folder, { recursive: true });
    const { outputFiles } = esbuild.buildSync({
      absWorkingDir: folder,
      entryPoints: ['app.js'],
      bundle: true,
      format: 'iife',
      charset: 'utf8',
      legalComments: 'inline',
      write: false,
    });
    // The mockup has no server, so its CLI reference is the file beside it.
    return outputFiles[0].text.replace('"/cli-tour"', '"../cli-tour/cli-tour.html"');
  } finally {
    fs.rmSync(folder, { recursive: true });
  }
}

/** The style sheets that index.html links to, with their fonts inside. */
const styles = (index) =>
  [...index.matchAll(/<link rel="stylesheet" href="\/([^"]+)">/g)]
    .map(([, file]) => text(place(file)))
    .join('\n')
    .replace(/url\("\/fonts\/([^"]+)"\)/g, (_, font) => {
      const data = fs.readFileSync(path.join(ui, 'fonts', font)).toString('base64');
      return `url("data:font/woff2;base64,${data}")`;
    });

function strip() {
  const themes = JSON.parse(text(root, 'docs/banner/themes.json'));
  const looks = [
    ...text(ui, 'theme.js')
      .match(/LOOKS = \[(.*?)\]/)[1]
      .matchAll(/'([^']+)'/g),
  ];
  const choices = looks.map(([, look]) => {
    const { name, swatch } = themes.find(({ id }) => id === look);
    return `<label><input type="radio" name="look" value="${look}"><i style="background: linear-gradient(135deg, ${swatch[0]} 50%, ${swatch[1]} 50%)"></i>${name}</label>`;
  });
  return `<aside class="mockup" aria-label="Mockup">
  <p>Mockup with sample data. Any name and password sign in to My registry.</p>
  <fieldset aria-label="Theme">${choices.join('')}</fieldset>
  <button type="button" onclick="this.parentNode.remove()">Hide this strip</button>
</aside>`;
}

/** The whole page. `ideas` has what docs/themes/mockup/ideas.css and ideas.js have. */
function render(ideas = { css: text(parts, 'ideas.css'), js: text(parts, 'ideas.js') }) {
  const index = text(ui, 'index.html');
  const body = index.slice(index.indexOf('<body>') + '<body>'.length, index.indexOf('</body>'));
  const inline = (code) =>
    `<script>\n${code.replaceAll('</script', '<\\/script').replaceAll('<!--', '<\\!--')}</script>`;
  return `<!doctype html>
<!-- Built by scripts/create-mockup.cjs. Don't edit this page: see "Try an idea" in docs/themes/DESIGN.md. -->
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Bocker interface mockup</title>
<meta name="claude:search" content="A clickable mockup of the Bocker desktop interface for containers, with sample data. Switch between its themes, light and dark, high contrast and brightness, run and stop sample containers, and try a pretend shell.">
<style>
${styles(index)}
${text(parts, 'strip.css')}
${ideas.css}</style>
${inline(`const TERMINAL_THEMES = ${text(ui, 'terminal-themes.json')};\n${text(parts, 'sample-data.js')}`)}
${inline(text(ui, 'theme.js'))}
</head>
<body>
${strip()}
${body}
${inline(script())}
${inline(ideas.js)}
</body>
</html>
`;
}

const stale = () => !fs.existsSync(output) || fs.readFileSync(output, 'utf8') !== render();

module.exports = { render, stale };

if (require.main === module) {
  if (stale()) fs.writeFileSync(output, render());
  console.log('docs/themes/mockup.html is up to date');
}
