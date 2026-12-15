'use strict';

// The optional BuildKit npm packages: pinned upstream binaries, fetched and
// checked by scripts/fetch-buildkit.sh, staged by scripts/stage-buildkit-package.cjs.
// Run with: node --test tests/packages/bocker/buildkit_packages.cjs

const test = require('node:test');
const assert = require('node:assert/strict');
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const pkg = path.resolve(__dirname, '../../../src/packages/bocker');
const manifest = JSON.parse(fs.readFileSync(path.join(pkg, 'package.json'), 'utf8'));
const pinsFile = path.join(pkg, 'scripts', 'buildkit.pins');

function readPins(file) {
  const pins = {};
  for (const line of fs.readFileSync(file, 'utf8').split('\n')) {
    const match = /^([a-z0-9_]+)=(\S+)$/.exec(line);
    if (match) pins[match[1]] = match[2];
  }
  return pins;
}

function scratch(t) {
  const root = fs.mkdtempSync(path.join(__dirname, 'bocker-buildkit-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  return root;
}

function sha256(file) {
  return crypto.createHash('sha256').update(fs.readFileSync(file)).digest('hex');
}

// Upstream-shaped archives with stand-in binaries, and pins that match them.
function upstream(root) {
  const work = path.join(root, 'upstream');
  fs.mkdirSync(path.join(work, 'bk', 'bin'), { recursive: true });
  fs.mkdirSync(path.join(work, 'rk'), { recursive: true });
  for (const name of ['buildkitd', 'buildctl', 'buildkit-runc']) {
    fs.writeFileSync(path.join(work, 'bk', 'bin', name), `#!/bin/sh\necho ${name}\n`, { mode: 0o755 });
  }
  for (const name of ['rootlesskit', 'rootlessctl']) {
    fs.writeFileSync(path.join(work, 'rk', name), `#!/bin/sh\necho ${name}\n`, { mode: 0o755 });
  }
  const files = {
    buildkit: path.join(work, 'buildkit.tar.gz'),
    rootlesskit: path.join(work, 'rootlesskit.tar.gz'),
    buildkitLicense: path.join(work, 'buildkit-LICENSE'),
    rootlesskitLicense: path.join(work, 'rootlesskit-LICENSE'),
  };
  assert.equal(spawnSync('tar', ['-czf', files.buildkit, '-C', path.join(work, 'bk'), 'bin']).status, 0);
  assert.equal(spawnSync('tar', ['-czf', files.rootlesskit, '-C', path.join(work, 'rk'), 'rootlesskit', 'rootlessctl']).status, 0);
  fs.writeFileSync(files.buildkitLicense, 'BuildKit Apache-2.0\n');
  fs.writeFileSync(files.rootlesskitLicense, 'RootlessKit Apache-2.0\n');
  const real = readPins(pinsFile);
  files.pins = path.join(work, 'buildkit.pins');
  fs.writeFileSync(files.pins, [
    `buildkit_version=${real.buildkit_version}`,
    `buildkit_amd64=${sha256(files.buildkit)}`,
    `buildkit_arm64=${sha256(files.buildkit)}`,
    `buildkit_license=${sha256(files.buildkitLicense)}`,
    `rootlesskit_version=${real.rootlesskit_version}`,
    `rootlesskit_x86_64=${sha256(files.rootlesskit)}`,
    `rootlesskit_aarch64=${sha256(files.rootlesskit)}`,
    `rootlesskit_license=${sha256(files.rootlesskitLicense)}`,
  ].join('\n') + '\n');
  return files;
}

function fetch(root, arch, files, extra = {}) {
  return spawnSync('sh', [path.join(pkg, 'scripts', 'fetch-buildkit.sh'), arch], {
    encoding: 'utf8',
    env: {
      ...process.env,
      BOCKER_PACKAGE_ROOT: root,
      BOCKER_BUILDKIT_PINS: files.pins,
      BOCKER_BUILDKIT_ARCHIVE: files.buildkit,
      BOCKER_BUILDKIT_LICENSE: files.buildkitLicense,
      BOCKER_ROOTLESSKIT_ARCHIVE: files.rootlesskit,
      BOCKER_ROOTLESSKIT_LICENSE: files.rootlesskitLicense,
      ...extra,
    },
  });
}

function stage(root, key) {
  return spawnSync(process.execPath, [path.join(pkg, 'scripts', 'stage-buildkit-package.cjs'), key], {
    encoding: 'utf8', env: { ...process.env, BOCKER_PACKAGE_ROOT: root },
  });
}

function packageRoot(root) {
  fs.copyFileSync(path.join(pkg, 'package.json'), path.join(root, 'package.json'));
  fs.mkdirSync(path.join(root, 'scripts'), { recursive: true });
  fs.copyFileSync(pinsFile, path.join(root, 'scripts', 'buildkit.pins'));
}

function packed(directory) {
  const pack = spawnSync('npm', ['pack', '--dry-run', '--json'], { cwd: directory, encoding: 'utf8' });
  assert.equal(pack.status, 0, pack.stderr);
  return JSON.parse(pack.stdout)[0].files.map(entry => entry.path).sort();
}

test('the pins name BuildKit and RootlessKit releases with a digest for each download', () => {
  const pins = readPins(pinsFile);
  assert.match(pins.buildkit_version, /^v0\.\d+\.\d+$/);
  assert.match(pins.rootlesskit_version, /^v\d+\.\d+\.\d+$/);
  for (const key of ['buildkit_amd64', 'buildkit_arm64', 'buildkit_license',
    'rootlesskit_x86_64', 'rootlesskit_aarch64', 'rootlesskit_license']) {
    assert.match(pins[key] || '', /^[0-9a-f]{64}$/, key);
  }
});

test('the main package leaves BuildKit to a package installed on request', () => {
  const optional = Object.keys(manifest.optionalDependencies || {});
  assert.ok(!optional.some(name => name.includes('buildkit')), 'every install would download BuildKit');
  for (const file of ['scripts/fetch-buildkit.sh', 'scripts/stage-buildkit-package.cjs', 'scripts/buildkit.pins']) {
    assert.ok(manifest.files.includes(file), file);
  }
});

test('fetching checks the archives and keeps the binaries and licences', (t) => {
  const root = scratch(t);
  const files = upstream(root);
  const result = fetch(root, 'arm64', files);
  assert.equal(result.status, 0, result.stderr);
  const out = path.join(root, 'native', 'buildkit-linux-arm64');
  assert.deepEqual(fs.readdirSync(out).sort(),
    ['buildctl', 'buildkit-LICENSE', 'buildkitd', 'rootlesskit', 'rootlesskit-LICENSE']);
  for (const name of ['buildkitd', 'buildctl', 'rootlesskit']) {
    assert.equal(fs.statSync(path.join(out, name)).mode & 0o111, 0o111, `${name} is executable`);
  }
  assert.equal(fs.readFileSync(path.join(out, 'rootlesskit-LICENSE'), 'utf8'), 'RootlessKit Apache-2.0\n');
});

test('fetching refuses an archive that does not match its pin', (t) => {
  const root = scratch(t);
  const files = upstream(root);
  fs.appendFileSync(files.rootlesskit, 'tampered');
  const result = fetch(root, 'x64', files);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /rootlesskit-x86_64\.tar\.gz does not match its pinned SHA-256/);
  assert.ok(!fs.existsSync(path.join(root, 'native', 'buildkit-linux-x64', 'rootlesskit')));
});

test('fetching refuses a licence that does not match its pin', (t) => {
  const root = scratch(t);
  const files = upstream(root);
  fs.appendFileSync(files.buildkitLicense, 'changed');
  const result = fetch(root, 'x64', files);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /BuildKit LICENSE does not match its pinned SHA-256/);
});

test('the fetch script accepts only x64 and arm64', () => {
  const result = spawnSync('sh', [path.join(pkg, 'scripts', 'fetch-buildkit.sh'), 'riscv64'], { encoding: 'utf8' });
  assert.equal(result.status, 2);
  assert.match(result.stderr, /usage: scripts\/fetch-buildkit\.sh x64\|arm64/);
});

test('staging writes a BuildKit platform package without buildctl', (t) => {
  const root = scratch(t);
  packageRoot(root);
  const files = upstream(root);
  assert.equal(fetch(root, 'arm64', files).status, 0);
  const result = stage(root, 'linux-arm64');
  assert.equal(result.status, 0, result.stderr);
  const out = path.join(root, 'npm', 'buildkit-linux-arm64');
  const staged = JSON.parse(fs.readFileSync(path.join(out, 'package.json'), 'utf8'));
  const pins = readPins(pinsFile);
  assert.equal(staged.name, '@sugatoray-ai/bocker-buildkit-linux-arm64');
  assert.equal(staged.version, manifest.version);
  assert.deepEqual(staged.os, ['linux']);
  assert.deepEqual(staged.cpu, ['arm64']);
  assert.equal(staged.license, 'Apache-2.0');
  assert.equal(staged.bin, undefined);
  assert.deepEqual(staged.bocker, { buildkit: pins.buildkit_version, rootlesskit: pins.rootlesskit_version });
  assert.deepEqual(packed(out), ['README.md', 'THIRD_PARTY.md', 'buildkit-LICENSE', 'buildkitd',
    'package.json', 'rootlesskit', 'rootlesskit-LICENSE']);
  for (const name of ['buildkitd', 'rootlesskit']) {
    assert.equal(fs.statSync(path.join(out, name)).mode & 0o111, 0o111, `${name} is executable`);
  }
  const third = fs.readFileSync(path.join(out, 'THIRD_PARTY.md'), 'utf8');
  assert.ok(third.includes(`https://github.com/moby/buildkit/tree/${pins.buildkit_version}`));
  assert.ok(third.includes(`https://github.com/rootless-containers/rootlesskit/tree/${pins.rootlesskit_version}`));
  assert.match(third, /unmodified/);
  assert.match(fs.readFileSync(path.join(out, 'README.md'), 'utf8'), /npm install --global @sugatoray-ai\/bocker-buildkit/);
});

test('staging writes the BuildKit package that pins both platform packages', (t) => {
  const root = scratch(t);
  packageRoot(root);
  const result = stage(root, 'main');
  assert.equal(result.status, 0, result.stderr);
  const out = path.join(root, 'npm', 'buildkit');
  const staged = JSON.parse(fs.readFileSync(path.join(out, 'package.json'), 'utf8'));
  assert.equal(staged.name, '@sugatoray-ai/bocker-buildkit');
  assert.equal(staged.version, manifest.version);
  assert.deepEqual(staged.os, ['linux']);
  assert.equal(staged.cpu, undefined);
  assert.equal(staged.license, 'Apache-2.0');
  assert.deepEqual(staged.optionalDependencies, {
    '@sugatoray-ai/bocker-buildkit-linux-x64': manifest.version,
    '@sugatoray-ai/bocker-buildkit-linux-arm64': manifest.version,
  });
  assert.deepEqual(packed(out), ['README.md', 'THIRD_PARTY.md', 'package.json']);
});

test('staging refuses a missing binary', (t) => {
  const root = scratch(t);
  packageRoot(root);
  const files = upstream(root);
  assert.equal(fetch(root, 'x64', files).status, 0);
  fs.rmSync(path.join(root, 'native', 'buildkit-linux-x64', 'rootlesskit'));
  const result = stage(root, 'linux-x64');
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Missing native\/buildkit-linux-x64\/rootlesskit\. Run scripts\/fetch-buildkit\.sh x64 first/);
});

test('staging refuses an unknown target', (t) => {
  const result = stage(scratch(t), 'darwin-arm64');
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Unknown target darwin-arm64\. Choose main, linux-x64 or linux-arm64/);
});
