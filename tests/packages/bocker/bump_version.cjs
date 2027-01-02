'use strict';

// scripts/bump-version.cjs: one command moves Bocker to a new version.
// Run with: node --test tests/packages/bocker/bump_version.cjs

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
// Planned packages have no version yet, so bumps leave them alone.
const { PLANNED } = require('../../../src/packages/bocker/scripts/planned-packages.cjs');
const released = (folder) => !(folder in PLANNED);

const repo = path.resolve(__dirname, '../../..');
const pkg = path.join(repo, 'src/packages/bocker');
const current = JSON.parse(fs.readFileSync(path.join(pkg, 'package.json'), 'utf8')).version;
const NEW = '9.8.7';

// A copy of the files a bump touches, laid out as in the repository.
function fixture(t) {
  const root = fs.mkdtempSync(path.join(os.tmpdir(), 'bocker-bump-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const copy = (relative) => fs.cpSync(path.join(repo, relative), path.join(root, relative), { recursive: true });
  for (const file of [
    'LICENSE',
    'SECURITY.md',
    'docs/.scrolls/SPEC.md',
    'docs/docker-cli-parity.md',
    'src/packages/bocker/bin',
    'src/packages/bocker/scripts',
    'src/packages/bocker/package.json',
    'src/packages/bocker/Cargo.toml',
    'src/packages/bocker/Cargo.lock',
    'src/packages/bocker/README.md',
  ])
    copy(file);
  for (const folder of fs.readdirSync(path.join(repo, 'src/platform-packages'))) {
    for (const file of ['package.json', 'README.md', 'CHANGELOG.md', '.gitignore']) {
      const relative = path.join('src/platform-packages', folder, file);
      if (fs.existsSync(path.join(repo, relative))) copy(relative);
    }
  }
  // A checkout already has the LICENSE and SECURITY.md copies that sync-platform-packages.cjs writes.
  const sync = spawnSync(
    process.execPath,
    [path.join(root, 'src/packages/bocker/scripts/sync-platform-packages.cjs')],
    { encoding: 'utf8' },
  );
  assert.equal(sync.status, 0, sync.stderr);
  return root;
}

function snapshot(root) {
  const files = {};
  const walk = (dir) => {
    for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
      const full = path.join(dir, entry.name);
      if (entry.isDirectory()) walk(full);
      else if (entry.name !== 'LICENSE')
        files[path.relative(root, full).split(path.sep).join('/')] = fs.readFileSync(full, 'utf8');
    }
  };
  walk(root);
  return files;
}

function bump(root, ...args) {
  return spawnSync(process.execPath, [path.join(root, 'src/packages/bocker/scripts/bump-version.cjs'), ...args], {
    encoding: 'utf8',
    env: { ...process.env, BOCKER_PACKAGE_ROOT_PATH: '' },
  });
}

function changed(before, after) {
  return Object.keys(after)
    .filter((file) => before[file] !== after[file])
    .sort();
}

test('bumps every place the version is written, and nothing else', (t) => {
  const root = fixture(t);
  const before = snapshot(root);
  const result = bump(root, NEW);
  assert.equal(result.status, 0, result.stderr);
  const after = snapshot(root);
  const files = changed(before, after);
  const platform = fs
    .readdirSync(path.join(root, 'src/platform-packages'))
    .filter(released)
    .map((f) => `src/platform-packages/${f}/package.json`);
  const changelogs = platform.map((file) => file.replace('package.json', 'CHANGELOG.md'));
  assert.deepEqual(
    files,
    [
      'docs/.scrolls/SPEC.md',
      'docs/docker-cli-parity.md',
      'src/packages/bocker/Cargo.lock',
      'src/packages/bocker/Cargo.toml',
      'src/packages/bocker/README.md',
      'src/packages/bocker/package.json',
      ...platform,
      ...changelogs,
    ].sort(),
  );
  for (const file of files.filter((name) => !changelogs.includes(name))) {
    const old = before[file].split('\n');
    const now = after[file].split('\n');
    assert.equal(now.length, old.length, file);
    old.forEach((line, i) => {
      if (line === now[i]) return;
      // The comparison can name a Buildx release with the same version as Bocker.
      const expected =
        file === 'docs/docker-cli-parity.md'
          ? line.replaceAll(`Bocker ${current}`, `Bocker ${NEW}`)
          : line.replaceAll(current, NEW);
      assert.equal(now[i], expected, `${file}:${i + 1}`);
    });
  }
  const main = JSON.parse(after['src/packages/bocker/package.json']);
  assert.equal(main.version, NEW);
  assert.ok(Object.values(main.optionalDependencies).every((v) => v === NEW));
  for (const file of platform) assert.equal(JSON.parse(after[file]).version, NEW, file);
  assert.match(after['src/packages/bocker/Cargo.toml'], new RegExp(`^version = "${NEW.replace(/\./g, '\\.')}"$`, 'm'));
  assert.ok(after['src/packages/bocker/Cargo.lock'].includes(`name = "bocker"\nversion = "${NEW}"`));
  assert.ok(!after['src/packages/bocker/README.md'].includes(`-${current}.tgz`));
  const check = spawnSync(
    process.execPath,
    [path.join(root, 'src/packages/bocker/scripts/sync-platform-packages.cjs'), '--check'],
    { encoding: 'utf8' },
  );
  assert.equal(check.status, 0, check.stderr);
  const reported = result.stdout
    .split('\n')
    .filter((line) => line.startsWith('Updated '))
    .map((line) => line.slice(8));
  assert.deepEqual(reported, [...new Set(reported)], 'reports each file once');
  assert.deepEqual([...reported].sort(), files, 'reports the changed files, relative to the repository');
});

test('adds an entry for the new version to the changelog of every companion package', (t) => {
  const root = fixture(t);
  const changelog = (folder) => path.join(root, 'src/platform-packages', folder, 'CHANGELOG.md');
  const read = (folder) => fs.readFileSync(changelog(folder), 'utf8');
  const start = Object.fromEntries(
    fs
      .readdirSync(path.join(root, 'src/platform-packages'))
      .filter(released)
      .map((folder) => {
        const text = read(folder).replace(/^## \[Unreleased\]\n[\s\S]*?(?=^## \[)/m, '## [Unreleased]\n\n');
        fs.writeFileSync(changelog(folder), text);
        return [folder, text];
      }),
  );
  const note = '### Fixed\n\n- The price is $1 and $&.\n\n';
  fs.writeFileSync(
    changelog('bocker-linux-x64'),
    start['bocker-linux-x64'].replace('## [Unreleased]\n\n', () => `## [Unreleased]\n\n${note}`),
  );
  const result = bump(root, NEW);
  assert.equal(result.status, 0, result.stderr);
  const today = new Date().toISOString().slice(0, 10);
  const none = 'No changes specific to this package.';
  const program = `${none} The \`bocker\` program is updated to this version.`;
  const image = `${none} The \`bocker\` program in the image is updated to this version.`;
  for (const [folder, text] of Object.entries(start)) {
    let entry = `${program}\n\n`;
    if (folder.startsWith('bocker-vm-')) entry = `${image}\n\n`;
    if (folder.startsWith('bocker-buildkit')) entry = `${none}\n\n`;
    if (folder === 'bocker-linux-x64') entry = note;
    const expected = text.replace('## [Unreleased]\n\n', () => `## [Unreleased]\n\n## [${NEW}] - ${today}\n\n${entry}`);
    assert.equal(read(folder), expected, folder);
  }
});

test('rejects a version that is not x.y.z', (t) => {
  const root = fixture(t);
  const before = snapshot(root);
  for (const bad of ['0.30', 'v0.30.0', '0.30.0.1', '']) {
    const result = bump(root, bad);
    assert.equal(result.status, 2, bad);
    assert.match(result.stderr, /usage|not a version/);
  }
  assert.equal(bump(root).status, 2);
  assert.deepEqual(changed(before, snapshot(root)), []);
});

test('refuses the version it already has', (t) => {
  const root = fixture(t);
  const result = bump(root, current);
  assert.equal(result.status, 1);
  assert.match(result.stderr, new RegExp(`already ${current.replace(/\./g, '\\.')}`));
});

test('writes nothing when a changelog has no place for the new version', (t) => {
  const root = fixture(t);
  const file = path.join(root, 'src/platform-packages/bocker-buildkit/CHANGELOG.md');
  fs.writeFileSync(file, fs.readFileSync(file, 'utf8').replace('## [Unreleased]\n', ''));
  const before = snapshot(root);
  const result = bump(root, NEW);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /bocker-buildkit\/CHANGELOG\.md/);
  assert.deepEqual(changed(before, snapshot(root)), []);
});

test('writes nothing when a place it expects is missing', (t) => {
  const root = fixture(t);
  const spec = path.join(root, 'docs/.scrolls/SPEC.md');
  fs.writeFileSync(spec, fs.readFileSync(spec, 'utf8').split(`## Bocker ${current}`).join('## Bocker'));
  const before = snapshot(root);
  const result = bump(root, NEW);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /docs\/\.scrolls\/SPEC\.md/);
  assert.deepEqual(changed(before, snapshot(root)), []);
});
