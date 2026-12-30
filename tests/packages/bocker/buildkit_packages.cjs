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
const platformPackages = path.resolve(pkg, '../../platform-packages');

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
    source: path.join(work, 'buildkit-source.tar.gz'),
  };
  fs.mkdirSync(path.join(work, 'src', 'buildkit', 'vendor'), { recursive: true });
  fs.writeFileSync(path.join(work, 'src', 'buildkit', 'vendor', 'modules.txt'), '# example.com/m v1.0.0\n');
  assert.equal(spawnSync('tar', ['-czf', files.source, '-C', path.join(work, 'src'), 'buildkit']).status, 0);
  assert.equal(spawnSync('tar', ['-czf', files.buildkit, '-C', path.join(work, 'bk'), 'bin']).status, 0);
  assert.equal(
    spawnSync('tar', ['-czf', files.rootlesskit, '-C', path.join(work, 'rk'), 'rootlesskit', 'rootlessctl']).status,
    0,
  );
  fs.writeFileSync(files.buildkitLicense, 'BuildKit Apache-2.0\n');
  fs.writeFileSync(files.rootlesskitLicense, 'RootlessKit Apache-2.0\n');
  const real = readPins(pinsFile);
  files.pins = path.join(work, 'buildkit.pins');
  fs.writeFileSync(
    files.pins,
    `${[
      `buildkit_version=${real.buildkit_version}`,
      `buildkit_amd64=${sha256(files.buildkit)}`,
      `buildkit_arm64=${sha256(files.buildkit)}`,
      `buildkit_license=${sha256(files.buildkitLicense)}`,
      `buildkit_source=${sha256(files.source)}`,
      `rootlesskit_version=${real.rootlesskit_version}`,
      `rootlesskit_x86_64=${sha256(files.rootlesskit)}`,
      `rootlesskit_aarch64=${sha256(files.rootlesskit)}`,
      `rootlesskit_license=${sha256(files.rootlesskitLicense)}`,
    ].join('\n')}\n`,
  );
  return files;
}

// Stands in for scripts/licenses.py: logs its arguments and writes the README.md index.
function licensesStub(root) {
  const log = path.join(root, 'licenses.log');
  const stub = path.join(root, 'licenses-stub.py');
  fs.writeFileSync(
    stub,
    `${[
      'import pathlib, sys',
      'args = sys.argv[1:]',
      `with open(${JSON.stringify(log)}, 'a') as log: log.write(' '.join(args) + '\\n')`,
      'out = pathlib.Path(args[2])',
      'out.mkdir(parents=True, exist_ok=True)',
      "(out / 'README.md').write_text('# ' + out.name + '\\n')",
    ].join('\n')}\n`,
  );
  return { stub, log };
}

function fetch(root, arch, files, extra = {}) {
  return spawnSync('sh', [path.join(pkg, 'scripts', 'fetch-buildkit.sh'), arch], {
    encoding: 'utf8',
    env: {
      ...process.env,
      BOCKER_LICENSES_PY_PATH: licensesStub(root).stub,
      BOCKER_BUILDKIT_SOURCE_PATH: files.source,
      BOCKER_PACKAGE_ROOT_PATH: root,
      BOCKER_BUILDKIT_PINS_PATH: files.pins,
      BOCKER_BUILDKIT_ARCHIVE_PATH: files.buildkit,
      BOCKER_BUILDKIT_LICENSE_PATH: files.buildkitLicense,
      BOCKER_ROOTLESSKIT_ARCHIVE_PATH: files.rootlesskit,
      BOCKER_ROOTLESSKIT_LICENSE_PATH: files.rootlesskitLicense,
      ...extra,
    },
  });
}

function stage(root, key) {
  return spawnSync(process.execPath, [path.join(pkg, 'scripts', 'stage-buildkit-package.cjs'), key], {
    encoding: 'utf8',
    env: { ...process.env, BOCKER_PACKAGE_ROOT_PATH: root },
  });
}

function packageRoot(root) {
  fs.copyFileSync(path.join(pkg, 'package.json'), path.join(root, 'package.json'));
  fs.mkdirSync(path.join(root, 'scripts'), { recursive: true });
  fs.copyFileSync(pinsFile, path.join(root, 'scripts', 'buildkit.pins'));
}

// A copy of src/packages/bocker's place in the repository, with the
// checked-in src/platform-packages beside it.
function packageTree(t) {
  const top = scratch(t);
  const root = path.join(top, 'src', 'packages', 'bocker');
  fs.mkdirSync(root, { recursive: true });
  packageRoot(root);
  const packages = path.join(top, 'src', 'platform-packages');
  fs.cpSync(platformPackages, packages, { recursive: true });
  for (const file of ['LICENSE', 'SECURITY.md']) {
    fs.copyFileSync(path.resolve(platformPackages, '../..', file), path.join(top, file));
  }
  return { root, packages };
}

function editTemplate(packages, name, edit) {
  const file = path.join(packages, name, 'package.json');
  fs.writeFileSync(file, `${JSON.stringify(edit(JSON.parse(fs.readFileSync(file, 'utf8'))), null, 2)}\n`);
}

function packed(directory) {
  const pack = spawnSync('npm', ['pack', '--dry-run', '--json'], { cwd: directory, encoding: 'utf8' });
  assert.equal(pack.status, 0, pack.stderr);
  return JSON.parse(pack.stdout)[0]
    .files.map((entry) => entry.path)
    .sort();
}

test('the pins name BuildKit and RootlessKit releases with a digest for each download', () => {
  const pins = readPins(pinsFile);
  assert.match(pins.buildkit_version, /^v0\.\d+\.\d+$/);
  assert.match(pins.rootlesskit_version, /^v\d+\.\d+\.\d+$/);
  for (const key of [
    'buildkit_amd64',
    'buildkit_arm64',
    'buildkit_license',
    'buildkit_source',
    'rootlesskit_x86_64',
    'rootlesskit_aarch64',
    'rootlesskit_license',
  ]) {
    assert.match(pins[key] || '', /^[0-9a-f]{64}$/, key);
  }
});

test('the main package leaves BuildKit to a package installed on request', () => {
  const optional = Object.keys(manifest.optionalDependencies || {});
  assert.ok(!optional.some((name) => name.includes('buildkit')), 'every install would download BuildKit');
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
  assert.deepEqual(fs.readdirSync(out).sort(), [
    'buildctl',
    'buildkit-LICENSE',
    'buildkitd',
    'licenses',
    'rootlesskit',
    'rootlesskit-LICENSE',
  ]);
  assert.deepEqual(fs.readdirSync(path.join(out, 'licenses')).sort(), ['buildctl', 'buildkitd', 'rootlesskit']);
  // BuildKit builds from vendored modules and records no sums, so their licences come from its source archive.
  const tree = `https://github.com/moby/buildkit/tree/${readPins(pinsFile).buildkit_version}`;
  // The script joins paths with "/" and Python on Windows writes CRLF.
  const dir = `${root}/native/buildkit-linux-arm64`;
  const cache = fs.readFileSync(path.join(root, 'licenses.log'), 'utf8').split(/\r?\n/).filter(Boolean);
  assert.deepEqual(cache, [
    `go ${dir}/buildkitd ${dir}/licenses/buildkitd --vendor ${files.source} --source ${tree}`,
    `go ${dir}/buildctl ${dir}/licenses/buildctl --vendor ${files.source} --source ${tree}`,
    `go ${dir}/rootlesskit ${dir}/licenses/rootlesskit --source https://github.com/rootless-containers/rootlesskit/tree/${readPins(pinsFile).rootlesskit_version}`,
  ]);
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

test('fetching refuses a BuildKit source archive that does not match its pin', (t) => {
  const root = scratch(t);
  const files = upstream(root);
  fs.appendFileSync(files.source, 'changed');
  const result = fetch(root, 'x64', files);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /BuildKit source does not match its pinned SHA-256/);
});

test('the fetch script accepts only x64 and arm64', () => {
  const result = spawnSync('sh', [path.join(pkg, 'scripts', 'fetch-buildkit.sh'), 'riscv64'], { encoding: 'utf8' });
  assert.equal(result.status, 2);
  assert.match(result.stderr, /usage: scripts\/fetch-buildkit\.sh x64\|arm64/);
});

test('staging writes a BuildKit platform package without buildctl', (t) => {
  const { root, packages } = packageTree(t);
  const files = upstream(root);
  assert.equal(fetch(root, 'arm64', files).status, 0);
  const result = stage(root, 'linux-arm64');
  assert.equal(result.status, 0, result.stderr);
  const out = path.join(packages, 'bocker-buildkit-linux-arm64');
  const staged = JSON.parse(fs.readFileSync(path.join(out, 'package.json'), 'utf8'));
  const pins = readPins(pinsFile);
  assert.equal(staged.name, '@bocker/buildkit-linux-arm64');
  assert.equal(staged.version, manifest.version);
  assert.deepEqual(staged.os, ['linux']);
  assert.deepEqual(staged.cpu, ['arm64']);
  assert.equal(staged.license, 'Apache-2.0');
  assert.equal(staged.bin, undefined);
  assert.deepEqual(staged.bocker, { buildkit: pins.buildkit_version, rootlesskit: pins.rootlesskit_version });
  assert.deepEqual(packed(out), [
    'CHANGELOG.md',
    'LICENSE',
    'README.md',
    'SECURITY.md',
    'THIRD_PARTY.md',
    'buildkit-LICENSE',
    'buildkitd',
    'licenses/buildkitd/README.md',
    'licenses/rootlesskit/README.md',
    'package.json',
    'rootlesskit',
    'rootlesskit-LICENSE',
  ]);
  for (const name of ['buildkitd', 'rootlesskit']) {
    assert.equal(fs.statSync(path.join(out, name)).mode & 0o111, 0o111, `${name} is executable`);
  }
  const third = fs.readFileSync(path.join(out, 'THIRD_PARTY.md'), 'utf8');
  assert.ok(third.includes(`https://github.com/moby/buildkit/tree/${pins.buildkit_version}`));
  assert.ok(third.includes(`https://github.com/rootless-containers/rootlesskit/tree/${pins.rootlesskit_version}`));
  assert.match(third, /unmodified/);
  assert.ok(third.includes('](licenses/buildkitd/README.md)'), 'THIRD_PARTY.md links the packaged licences');
  assert.ok(third.includes('](licenses/rootlesskit/README.md)'));
  assert.ok(
    third.includes(`](https://github.com/moby/buildkit/blob/${pins.buildkit_version}/LICENSE)`),
    'and where they come from',
  );
  assert.match(fs.readFileSync(path.join(out, 'README.md'), 'utf8'), /npm install --global @bocker\/buildkit/);
});

test('staging refuses a BuildKit package without licence texts', (t) => {
  const { root } = packageTree(t);
  const files = upstream(root);
  assert.equal(fetch(root, 'x64', files).status, 0);
  fs.rmSync(path.join(root, 'native', 'buildkit-linux-x64', 'licenses', 'rootlesskit'), { recursive: true });
  const result = stage(root, 'linux-x64');
  assert.notEqual(result.status, 0);
  assert.match(
    result.stderr,
    /Missing native\/buildkit-linux-x64\/licenses\/rootlesskit\. Run scripts\/fetch-buildkit\.sh x64 first/,
  );
});

test('staging writes the BuildKit package that pins both platform packages', (t) => {
  const { root, packages } = packageTree(t);
  const result = stage(root, 'main');
  assert.equal(result.status, 0, result.stderr);
  const out = path.join(packages, 'bocker-buildkit');
  const staged = JSON.parse(fs.readFileSync(path.join(out, 'package.json'), 'utf8'));
  assert.equal(staged.name, '@bocker/buildkit');
  assert.equal(staged.version, manifest.version);
  assert.deepEqual(staged.os, ['linux']);
  assert.equal(staged.cpu, undefined);
  assert.equal(staged.license, 'Apache-2.0');
  assert.deepEqual(staged.optionalDependencies, {
    '@bocker/buildkit-linux-x64': manifest.version,
    '@bocker/buildkit-linux-arm64': manifest.version,
  });
  assert.deepEqual(packed(out), [
    'CHANGELOG.md',
    'LICENSE',
    'README.md',
    'SECURITY.md',
    'THIRD_PARTY.md',
    'package.json',
  ]);
});

test('staging refuses a missing binary', (t) => {
  const { root } = packageTree(t);
  const files = upstream(root);
  assert.equal(fetch(root, 'x64', files).status, 0);
  fs.rmSync(path.join(root, 'native', 'buildkit-linux-x64', 'rootlesskit'));
  const result = stage(root, 'linux-x64');
  assert.notEqual(result.status, 0);
  assert.match(
    result.stderr,
    /Missing native\/buildkit-linux-x64\/rootlesskit\. Run scripts\/fetch-buildkit\.sh x64 first/,
  );
});

test('the BuildKit packages are maintained in src/platform-packages', () => {
  const pins = readPins(pinsFile);
  const names = fs
    .readdirSync(platformPackages)
    .filter((name) => name.startsWith('bocker-buildkit'))
    .sort();
  assert.deepEqual(names, ['bocker-buildkit', 'bocker-buildkit-linux-arm64', 'bocker-buildkit-linux-x64']);
  for (const name of names) {
    const directory = path.join(platformPackages, name);
    const template = JSON.parse(fs.readFileSync(path.join(directory, 'package.json'), 'utf8'));
    assert.equal(template.name, `@bocker/${name.replace(/^bocker-/, '')}`);
    assert.equal(template.version, manifest.version);
    assert.equal(template.license, 'Apache-2.0');
    assert.deepEqual(template.publishConfig, { access: 'public' });
    assert.deepEqual(template.os, ['linux']);
    assert.ok(
      fs
        .readFileSync(path.join(directory, 'README.md'), 'utf8')
        .replace(/\r\n/g, '\n')
        .replace(/^!\[.*\]\(.*\)\n\n/, '') // the banner
        .startsWith(`# @bocker/${name.replace(/^bocker-/, '')}\n`),
    );
    assert.ok(
      fs
        .readFileSync(path.join(directory, '.gitignore'), 'utf8')
        .replace(/\r\n/g, '\n')
        .endsWith('/*\n!/.gitignore\n!/package.json\n!/README.md\n!/CHANGELOG.md\n!/LICENSE\n!/SECURITY.md\n'),
    );
  }
  const main = JSON.parse(fs.readFileSync(path.join(platformPackages, 'bocker-buildkit', 'package.json'), 'utf8'));
  assert.deepEqual(main.files, ['README.md', 'CHANGELOG.md', 'SECURITY.md', 'THIRD_PARTY.md']);
  assert.deepEqual(main.optionalDependencies, {
    '@bocker/buildkit-linux-x64': manifest.version,
    '@bocker/buildkit-linux-arm64': manifest.version,
  });
  for (const arch of ['x64', 'arm64']) {
    const template = JSON.parse(
      fs.readFileSync(path.join(platformPackages, `bocker-buildkit-linux-${arch}`, 'package.json'), 'utf8'),
    );
    assert.deepEqual(template.cpu, [arch]);
    assert.deepEqual(template.bocker, { buildkit: pins.buildkit_version, rootlesskit: pins.rootlesskit_version });
    assert.deepEqual([...template.files].sort(), [
      'CHANGELOG.md',
      'README.md',
      'SECURITY.md',
      'THIRD_PARTY.md',
      'buildkit-LICENSE',
      'buildkitd',
      'licenses',
      'rootlesskit',
      'rootlesskit-LICENSE',
    ]);
  }
});

test('staging refuses BuildKit pins that the sync script has not copied', (t) => {
  const { root, packages } = packageTree(t);
  const files = upstream(root);
  assert.equal(fetch(root, 'x64', files).status, 0);
  editTemplate(packages, 'bocker-buildkit-linux-x64', (m) => ({
    ...m,
    bocker: { buildkit: 'v0.1.0', rootlesskit: 'v0.1.0' },
  }));
  const result = stage(root, 'linux-x64');
  assert.notEqual(result.status, 0);
  assert.ok(
    result.stderr.includes(
      'src/platform-packages/bocker-buildkit-linux-x64/package.json: "bocker" must be {"buildkit":',
    ),
    result.stderr,
  );
  assert.ok(result.stderr.includes('Run node scripts/sync-platform-packages.cjs.'), result.stderr);
});

test('syncing updates the BuildKit versions and keeps their licence', (t) => {
  const { root, packages } = packageTree(t);
  const pins = fs
    .readFileSync(path.join(root, 'scripts', 'buildkit.pins'), 'utf8')
    .replace(/^buildkit_version=.*$/m, 'buildkit_version=v0.99.0');
  fs.writeFileSync(path.join(root, 'scripts', 'buildkit.pins'), pins);
  const main = { ...manifest, version: '9.9.9' };
  fs.writeFileSync(path.join(root, 'package.json'), `${JSON.stringify(main, null, 2)}\n`);
  const result = spawnSync(process.execPath, [path.join(pkg, 'scripts', 'sync-platform-packages.cjs')], {
    encoding: 'utf8',
    env: { ...process.env, BOCKER_PACKAGE_ROOT_PATH: root },
  });
  assert.equal(result.status, 0, result.stderr);
  const read = (name) => JSON.parse(fs.readFileSync(path.join(packages, name, 'package.json'), 'utf8'));
  assert.deepEqual(read('bocker-buildkit').optionalDependencies, {
    '@bocker/buildkit-linux-x64': '9.9.9',
    '@bocker/buildkit-linux-arm64': '9.9.9',
  });
  for (const name of ['bocker-buildkit', 'bocker-buildkit-linux-x64', 'bocker-buildkit-linux-arm64']) {
    assert.equal(read(name).version, '9.9.9');
    assert.equal(read(name).license, 'Apache-2.0');
  }
  assert.equal(read('bocker-buildkit-linux-arm64').bocker.buildkit, 'v0.99.0');
});

test('staging refuses an unknown target', (t) => {
  const result = stage(scratch(t), 'darwin-arm64');
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Unknown target darwin-arm64\. Choose main, linux-x64 or linux-arm64/);
});
