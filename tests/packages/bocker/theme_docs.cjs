'use strict';

// scripts/theme-docs.cjs and docs/themes/: the design documents of the themes.
// Run with: node --test tests/packages/bocker/theme_docs.cjs

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const yaml = require('yaml');

const pkgRoot = path.resolve(__dirname, '../../../src/packages/bocker');
const dir = path.join(pkgRoot, 'docs/themes');
const read = (file) => fs.readFileSync(path.join(pkgRoot, file), 'utf8');
const { palette, stale } = require(path.join(pkgRoot, 'scripts/theme-docs.cjs'));

// The themes that a page can show, as theme.js lists them.
const looks = [
  ...read('src/desktop/ui/theme.js')
    .match(/LOOKS = \[(.*?)\]/)[1]
    .matchAll(/'([^']+)'/g),
].map(([, look]) => look);
const document = (look) => fs.readFileSync(path.join(dir, `DESIGN_${look}.md`), 'utf8');
const front = (text) => yaml.parse(text.split(/^---$/m)[1]);
const headings = (text) => [...text.matchAll(/^## (.*)$/gm)].map(([, heading]) => heading);

// The order that the DESIGN.md format asks for.
const ORDER = [
  'Overview',
  'Colors',
  'Typography',
  'Layout',
  'Elevation & Depth',
  'Shapes',
  'Motion',
  'Voice & Content Strategy',
  'Components',
  "Do's and Don'ts",
];

test('every theme has its own design document, and DESIGN.md links to each', () => {
  const files = fs.readdirSync(dir).filter((file) => /^DESIGN_/.test(file));
  assert.deepEqual(files.sort(), looks.map((look) => `DESIGN_${look}.md`).sort());
  const shared = fs.readFileSync(path.join(dir, 'DESIGN.md'), 'utf8');
  for (const file of files) assert.ok(shared.includes(`](${file})`), file);
});

test('the documents have the colors of theme.css', () => {
  assert.deepEqual(stale(), [], 'run npm run themes:docs at the repository root');
  const { colors } = front(document('lightsout'));
  assert.equal(colors.light.accent, '#0f6cbd');
  assert.equal(colors.dark.accent, '#1d9bf0');
  assert.equal(colors.dark.page, '#000');
});

test('a color takes the last rule that applies, and follows its references', () => {
  const css = `
    :root { --page: #fff; --text: #111; --bar: var(--text); }
    :root[data-look="a"] { --page: #eee; }
    :root[data-look="a"][data-theme="dark"] { --text: #ddd; }
    :root[data-contrast="high"][data-look][data-theme] { --page: red; }
    :root[data-dim] { --page: red; }`;
  assert.deepEqual(palette(css, 'a', 'light'), { page: '#eee', text: '#111', bar: '#111' });
  assert.deepEqual(palette(css, 'a', 'dark'), { page: '#eee', text: '#ddd', bar: '#ddd' });
});

test('a changed color makes the document stale', () => {
  const css = read('src/desktop/ui/theme.css');
  assert.deepEqual(stale(css.replace('--accent: #ffd633', '--accent: #ffd634')), ['DESIGN_panes.md']);
});

test('the documents follow the DESIGN.md format', () => {
  for (const file of ['DESIGN.md', ...looks.map((look) => `DESIGN_${look}.md`)]) {
    const text = fs.readFileSync(path.join(dir, file), 'utf8');
    const values = front(text);
    assert.ok(values.name && values.description, file);
    const found = headings(text);
    assert.deepEqual(
      found.filter((name) => ORDER.includes(name)),
      ORDER.filter((name) => found.includes(name)),
      file,
    );
    assert.ok(
      ['Overview', 'Colors', 'Components', "Do's and Don'ts"].every((name) => found.includes(name)),
      file,
    );
    // Each {reference} names a value of the same document.
    for (const [, reference] of JSON.stringify(values).matchAll(/\{([a-z][\w.-]*)\}/g)) {
      assert.ok(
        reference.split('.').reduce((value, key) => value?.[key], values) !== undefined,
        `${file}: ${reference}`,
      );
    }
    for (const [, link] of text.matchAll(/\]\((?!https?:|#)([^)#]+)/g)) {
      assert.ok(fs.existsSync(path.join(dir, link)), `${file}: ${link}`);
    }
  }
});

test('the banners have the same themes, with the same names and brand colors', () => {
  const themes = JSON.parse(read('docs/banner/themes.json'));
  const css = read('src/desktop/ui/theme.css');
  const names = new Map(
    [...read('src/desktop/ui/settings.js').matchAll(/\['([\w-]+)', '([^',]+)[^']*'\]/g)].map(([, id, name]) => [
      id,
      name,
    ]),
  );
  assert.deepEqual(
    themes.slice(0, looks.length).map(({ id }) => id),
    looks,
  );
  for (const { id, name, banner } of themes.slice(0, looks.length)) {
    assert.equal(name, names.get(id));
    assert.equal(banner.a, palette(css, id, 'dark').brand, id);
  }
});
