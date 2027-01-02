'use strict';

const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const test = require('node:test');
const yaml = require('yaml');
// Planned packages aren't published, so their keywords aren't synced yet.
const { PLANNED } = require('../../../src/packages/bocker/scripts/planned-packages.cjs');

const repo = path.resolve(__dirname, '../../..');
const config = 'meta/package-keywords.yml';
const script = path.join(repo, 'scripts/sync-package-keywords.cjs');
const platforms = 'src/platform-packages';
const files = [
  'src/packages/bocker/package.json',
  ...fs
    .readdirSync(path.join(repo, platforms))
    .filter((folder) => !(folder in PLANNED))
    .map((folder) => `${platforms}/${folder}/package.json`),
];

function fixture(t) {
  const cwd = fs.mkdtempSync(path.join(os.tmpdir(), 'bocker-keywords-'));
  t.after(() => fs.rmSync(cwd, { recursive: true, force: true }));
  for (const file of files) {
    fs.mkdirSync(path.dirname(path.join(cwd, file)), { recursive: true });
    fs.copyFileSync(path.join(repo, file), path.join(cwd, file));
  }
  fs.mkdirSync(path.join(cwd, 'meta'));
  const settings = yaml.parse(fs.readFileSync(path.join(repo, config), 'utf8'));
  settings.shared.push('shared-test');
  return {
    settings,
    read: () => files.map((file) => JSON.parse(fs.readFileSync(path.join(cwd, file), 'utf8'))),
    run(...args) {
      fs.writeFileSync(path.join(cwd, config), yaml.stringify(settings));
      return spawnSync(process.execPath, [script, ...args], { cwd, encoding: 'utf8' });
    },
  };
}

test('checked-in npm keywords match the YAML for every package', () => {
  const { shared, packages } = yaml.parse(fs.readFileSync(path.join(repo, config), 'utf8'));
  for (const file of files) {
    const { name, keywords } = JSON.parse(fs.readFileSync(path.join(repo, file), 'utf8'));
    assert.deepEqual(keywords, [...shared, ...packages[name]], name);
  }
});

test('check detects drift without writing and sync changes only keywords once', (t) => {
  const { settings, read, run } = fixture(t);
  settings.packages['@bocker/linux-x64'].push('specific-test');
  const before = read();
  const check = run('--check');
  assert.equal(check.status, 1);
  assert.match(check.stderr, /@bocker\/linux-x64/);
  assert.deepEqual(read(), before);
  const sync = run();
  assert.equal(sync.status, 0, sync.stderr);
  assert.deepEqual(
    read(),
    before.map((pkg) => ({
      ...pkg,
      keywords: [...settings.shared, ...settings.packages[pkg.name]],
    })),
  );
  assert.equal(run('--check').status, 0);
  assert.equal(run().stdout, '');
});

for (const problem of ['missing', 'unknown', 'invalid']) {
  test(`${problem} package configuration fails before writing any manifest`, (t) => {
    const { settings, read, run } = fixture(t);
    const name = '@bocker/vm-win32-x64';
    if (problem === 'missing') delete settings.packages[name];
    if (problem === 'unknown') settings.packages['@bocker/typo'] = ['linux'];
    if (problem === 'invalid') settings.packages[name] = [' '];
    const before = read();
    const result = run();
    assert.equal(result.status, 1);
    assert.match(result.stderr, /@bocker\//);
    assert.deepEqual(read(), before);
  });
}
