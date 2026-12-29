'use strict';

// scripts/create-banner.cjs: the banner pages and PNGs in docs/banner/.
// Run with: node --test tests/packages/bocker/create_banner.cjs

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');

const pkgRoot = path.resolve(__dirname, '../../../src/packages/bocker');
const pkg = JSON.parse(fs.readFileSync(path.join(pkgRoot, 'package.json'), 'utf8'));
const { folders } = require(path.join(pkgRoot, 'scripts/platform-packages.cjs'));
const { banners, loadValues, render, stale } = require(path.join(pkgRoot, 'scripts/create-banner.cjs'));

test('the committed pages and PNGs match the config, the template and the package version', () => {
  assert.deepEqual(stale(), [], 'run npm run banner:png at the repository root');
});

test('a changed page makes both committed files stale', () => {
  const [first, ...rest] = banners();
  const changed = { ...first, values: { ...first.values, tagline: 'Changed' } };
  assert.deepEqual(stale([changed, ...rest]), ['bocker-banner.html', 'banner_2x.png']);
});

test('every companion package has a banner naming it, its files and no version', () => {
  const companions = banners().slice(1);
  assert.deepEqual(companions.map(({ values }) => values.file_name).sort(), [...folders()].sort());
  for (const { values, png } of companions) {
    const folder = path.resolve(pkgRoot, '../../platform-packages', values.file_name);
    const { name, files } = JSON.parse(fs.readFileSync(path.join(folder, 'package.json'), 'utf8'));
    const html = render(values);
    assert.ok(html.includes(`<p class="package" data-edit>${name}</p>`), name);
    assert.ok(!html.includes(pkg.version), `${name}: a version would make the image stale on every bump`);
    if (values.features_label === 'contents') {
      assert.ok(!values.features.includes('SECURITY.md'), `${name}: a banner leaves out the notices`);
      assert.ok(values.features.length && values.features.every((file) => files.includes(file)), name);
    }
    const url = `https://raw.githubusercontent.com/sugatoray/bocker/master/src/packages/bocker/docs/banner/platform-packages/${path.basename(png)}`;
    assert.equal(fs.readFileSync(path.join(folder, 'README.md'), 'utf8').split('\n')[0], `![${name}](${url})`);
  }
});

test('a PowerShell prompt is escaped wherever it appears', () => {
  const { values } = banners().find((banner) => banner.values.file_name === 'bocker-win32-x64');
  const html = render(values);
  assert.ok(html.includes('<span class="dollar">PS&gt;</span>'));
  assert.ok(html.includes('<span class="p">PS&gt;</span> bocker run'));
});

test('the banner takes its version, licence and package name from package.json', () => {
  const html = render();
  assert.ok(html.includes(`<b>v${pkg.version}</b> · Node ≥ 22`));
  assert.ok(html.includes(`>${pkg.license}</span>`));
  assert.ok(html.includes(`npm install -g ${pkg.name}<`));
  assert.ok(html.includes('github.com/sugatoray/bocker<'));
  assert.doesNotMatch(html, /\{\{ \w+ \}\}/);
});

test('values are escaped, comments dimmed and flags coloured', () => {
  const html = render({
    ...loadValues(),
    tagline: '<b>&</b>',
    install_style: 'chips',
    install_commands: ['a b   # why'],
    terminal_lines: ['$ bocker run --rm x   # note', 'plain'],
  });
  assert.ok(html.includes('&lt;b&gt;&amp;&lt;/b&gt;'));
  assert.ok(html.includes('<div class="install-chips">'));
  assert.ok(html.includes('a b<span class="cmt">   # why</span>'));
  assert.ok(html.includes('bocker run <span class="f">--rm</span> x<span class="c">   # note</span>'));
  assert.ok(html.includes('<span class="o">plain</span>'));
});

test('bad themes and install settings are errors', () => {
  const values = loadValues();
  assert.throws(() => render({ ...values, theme: 'nope' }), /unknown theme: nope/);
  assert.throws(() => render({ ...values, install_style: 'row' }), /box or chips/);
  assert.throws(() => render({ ...values, install_style: 'chips', install_commands: ['a', 'b', 'c'] }), /1 to 2/);
});

test('the banner stays out of the npm package', () => {
  assert.ok(!pkg.files.some((entry) => entry.startsWith('docs') || entry.includes('banner')));
});
