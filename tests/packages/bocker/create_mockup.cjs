'use strict';

// scripts/create-mockup.cjs: the clickable mockup of `bocker ui`, in docs/themes/.
// theme_mockup.py clicks through it in a browser.
// Run with: node --test tests/packages/bocker/create_mockup.cjs

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const pkgRoot = path.resolve(__dirname, '../../../src/packages/bocker');
const read = (file) => fs.readFileSync(path.join(pkgRoot, file), 'utf8');
const { render, stale } = require(path.join(pkgRoot, 'scripts/create-mockup.cjs'));

test('the committed mockup matches the interface, its sample data and the ideas', () => {
  assert.equal(stale(), false, 'run npm run mockup at the repository root');
});

test('the mockup is one file that loads nothing else', () => {
  const html = render();
  assert.doesNotMatch(html, /<(script|link|img)[^>]*\s(src|href)=/);
  const urls = [...html.matchAll(/url\(\s*["']?([^"')]{0,40})/g)].map(([, url]) => url);
  assert.ok(urls.length >= 5);
  assert.ok(
    urls.every((url) => url.startsWith('data:font/woff2;base64,')),
    urls.join('\n'),
  );
});

test('the mockup has the real files of the interface, and every theme', () => {
  const html = render();
  assert.ok(html.includes(read('src/desktop/ui/theme.js')));
  assert.ok(html.includes(read('src/desktop/ui/app.css')));
  const looks = read('src/desktop/ui/theme.js')
    .match(/LOOKS = \[(.*?)\]/)[1]
    .replaceAll("'", '')
    .split(', ');
  assert.deepEqual(
    [...html.matchAll(/name="look" value="([\w-]+)"/g)].map(([, look]) => look),
    looks,
  );
});

test('an idea comes after the interface, so that it wins', () => {
  const html = render({ css: '.idea { color: red; }', js: 'window.idea = 1;' });
  assert.ok(html.indexOf('.idea {') > html.indexOf(read('src/desktop/ui/panes.css')));
  assert.ok(html.indexOf('window.idea = 1;') > html.indexOf("querySelector('#settings')"));
});
