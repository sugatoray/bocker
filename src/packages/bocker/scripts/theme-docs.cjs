'use strict';

// Copy the colors of the themes from src/desktop/ui/theme.css into the front
// matter of docs/themes/DESIGN_<theme>.md. The rest of each document is written
// by hand. It is a maintainer tool: nothing here ships in the npm packages.
// Run it from the repository root: npm run themes:docs

const fs = require('node:fs');
const path = require('node:path');

const root = path.resolve(__dirname, '..');
const dir = path.join(root, 'docs', 'themes');
const theme = () => fs.readFileSync(path.join(root, 'src/desktop/ui/theme.css'), 'utf8');

/** The color tokens of a theme, without high contrast and the dimmer page. */
function palette(css, look, colors) {
  const rules = [];
  for (const [, selector, body] of css.replace(/\/\*.*?\*\//gs, '').matchAll(/^\s*(:root\S*) \{([^}]*)\}/gm)) {
    const parts = [...selector.matchAll(/\[([\w-]+)(?:(\^?=)"([^"]*)")?\]/g)];
    const applies = parts.every(([, name, operator, value]) => {
      const actual = { 'data-look': look, 'data-theme': colors }[name];
      if (!actual) return false;
      return !operator || (operator === '=' ? actual === value : actual.startsWith(value));
    });
    if (applies) rules.push({ weight: parts.length, body });
  }
  const values = {};
  // The sort keeps the order of rules with the same weight.
  for (const { body } of rules.sort((a, b) => a.weight - b.weight)) {
    for (const [, name, value] of body.matchAll(/--([\w-]+): ([^;]+);/g)) values[name] = value;
  }
  const follow = (value) => value.replace(/^var\(--([\w-]+)\)$/, (_, name) => follow(values[name]));
  return Object.fromEntries(
    Object.entries(values)
      .map(([name, value]) => [name, follow(value)])
      .filter(([, value]) => /^(#|rgb|transparent)/.test(value)),
  );
}

/** The `colors:` part of a document's front matter. */
function colorsYaml(css, look) {
  const group = (colors) => [
    `  ${colors}:`,
    ...Object.entries(palette(css, look, colors))
      // Only the Lights Out themes draw the glow.
      .filter(([name]) => name !== 'glow' || look.startsWith('lightsout'))
      .map(([name, value]) => `    ${name}: "${value}"`),
  ];
  return [
    'colors:',
    `  primary: "${palette(css, look, 'light').accent}"`,
    ...group('light'),
    ...group('dark'),
    '',
  ].join('\n');
}

/** Each theme's document, and the text that it should have. */
function documents(css = theme()) {
  return fs
    .readdirSync(dir)
    .filter((file) => /^DESIGN_.+\.md$/.test(file))
    .map((file) => {
      const now = fs.readFileSync(path.join(dir, file), 'utf8');
      const look = file.slice('DESIGN_'.length, -'.md'.length);
      return { file, now, wanted: now.replace(/^colors:\n(?: .*\n)*/m, () => colorsYaml(css, look)) };
    });
}

/** The documents whose colors differ from the style sheet. */
const stale = (css) =>
  documents(css)
    .filter(({ now, wanted }) => now !== wanted)
    .map(({ file }) => file);

module.exports = { palette, stale };

if (require.main === module) {
  for (const { file, now, wanted } of documents()) {
    if (now === wanted) continue;
    fs.writeFileSync(path.join(dir, file), wanted);
    console.log(`wrote docs/themes/${file}`);
  }
}
