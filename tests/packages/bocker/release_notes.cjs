'use strict';

// The list of npm packages in the notes of a GitHub release:
// scripts/release-notes.cjs.
// Run with: node --test tests/packages/bocker/release_notes.cjs

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
// Planned packages are not released yet, so release notes leave them out.
const { PLANNED } = require('../../../src/packages/bocker/scripts/planned-packages.cjs');

const repo = path.resolve(__dirname, '../../..');
const pkg = path.join(repo, 'src/packages/bocker');
const script = path.join(pkg, 'scripts', 'release-notes.cjs');

const run = (args = [], env = {}) =>
  spawnSync(process.execPath, [script, ...args], { encoding: 'utf8', env: { ...process.env, ...env } });

test('lists the npm packages by platform, at the version of package.json', (t) => {
  const root = fs.mkdtempSync(path.join(__dirname, 'bocker-notes-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  fs.writeFileSync(path.join(root, 'package.json'), '{"name": "@sugatoray-ai/bocker", "version": "9.8.7"}');
  const result = run([], { BOCKER_PACKAGE_ROOT_PATH: root });
  assert.equal(result.status, 0, result.stderr);
  const link = (name) => `- [${name}](https://www.npmjs.com/package/${name}/v/9.8.7)`;
  const section = (title, ...names) => ['', `**${title}**`, '', ...names.map(link)];
  assert.equal(
    result.stdout,
    [
      '## npm packages',
      '',
      'Install Bocker with `npm install --global @sugatoray-ai/bocker@9.8.7`. npm picks the right package for your platform.',
      ...section('Main package', '@sugatoray-ai/bocker'),
      ...section('Linux', '@bocker/linux-x64', '@bocker/linux-arm64'),
      ...section('macOS', '@bocker/darwin-arm64', '@bocker/darwin-x64'),
      ...section('Windows', '@bocker/win32-x64', '@bocker/win32-arm64'),
      ...section(
        'VM images for macOS and Windows (optional)',
        '@bocker/vm-darwin-arm64',
        '@bocker/vm-darwin-x64',
        '@bocker/vm-win32-x64',
        '@bocker/vm-win32-arm64',
      ),
      ...section(
        'BuildKit (optional)',
        '@bocker/buildkit',
        '@bocker/buildkit-linux-x64',
        '@bocker/buildkit-linux-arm64',
      ),
      '',
    ].join('\n'),
  );
});

test('lists every package of the repository once', () => {
  const read = (dir) => JSON.parse(fs.readFileSync(path.join(dir, 'package.json'), 'utf8'));
  const platforms = path.join(repo, 'src/platform-packages');
  const main = read(pkg);
  const names = [
    main,
    ...fs
      .readdirSync(platforms)
      .filter((dir) => !(dir in PLANNED))
      .map((dir) => read(path.join(platforms, dir))),
  ].map((m) => m.name);
  const listed = [...run().stdout.matchAll(/^- \[(.+?)\]\(https:\/\/www\.npmjs\.com\/package\/(.+)\/v\/(.+)\)$/gm)];
  assert.deepEqual(listed.map((match) => match[1]).sort(), names.sort());
  for (const [, text, name, version] of listed) {
    assert.equal(name, text);
    assert.equal(version, main.version);
  }
});

test('refuses arguments', () => {
  const result = run(['0.32.0']);
  assert.equal(result.status, 2);
  assert.match(result.stderr, /usage/);
});
