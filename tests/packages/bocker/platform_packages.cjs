'use strict';

// Per-platform npm packages: the launcher, the main manifest and staging.
// Run with: node --test tests/packages/bocker/platform_packages.cjs

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { execFileSync, spawnSync } = require('node:child_process');

const pkg = path.resolve(__dirname, '../../../src/packages/bocker');
const manifest = JSON.parse(fs.readFileSync(path.join(pkg, 'package.json'), 'utf8'));
const linux = ['linux-x64', 'linux-arm64'];
const desktop = ['darwin-arm64', 'darwin-x64', 'win32-x64', 'win32-arm64'];

function scratch(t) {
  const root = fs.mkdtempSync(path.join(__dirname, 'bocker-platform-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  return root;
}

// Lay out node_modules/@sugatoray-ai/bocker with the real launcher files.
function installMain(root) {
  const main = path.join(root, 'node_modules', '@sugatoray-ai', 'bocker');
  fs.mkdirSync(path.join(main, 'bin'), { recursive: true });
  for (const file of fs.readdirSync(path.join(pkg, 'bin'))) {
    fs.copyFileSync(path.join(pkg, 'bin', file), path.join(main, 'bin', file));
  }
  fs.copyFileSync(path.join(pkg, 'package.json'), path.join(main, 'package.json'));
  return main;
}

function fakeBinary(directory, script) {
  fs.mkdirSync(directory, { recursive: true });
  const file = path.join(directory, 'bocker');
  fs.writeFileSync(file, `#!/bin/sh\n${script}\n`, { mode: 0o755 });
  return file;
}

function installPlatform(parent, key, script) {
  const directory = path.join(parent, 'node_modules', '@sugatoray-ai', `bocker-${key}`);
  fakeBinary(directory, script);
  fs.writeFileSync(path.join(directory, 'package.json'),
    JSON.stringify({ name: `@sugatoray-ai/bocker-${key}`, version: manifest.version }));
  return directory;
}

// Run the launcher as if on another platform.
function launch(main, args, platform = process.platform, arch = process.arch, env = process.env) {
  const entry = path.join(main, 'bin', 'bocker.cjs');
  const prelude = `Object.defineProperty(process, 'platform', { value: ${JSON.stringify(platform)} });`
    + `Object.defineProperty(process, 'arch', { value: ${JSON.stringify(arch)} });`
    + 'require(process.argv[1]);';
  return spawnSync(process.execPath, ['-e', prelude, '--', entry, ...args], { encoding: 'utf8', env });
}

const host = `${process.platform}-${process.arch}`;

test('the main package installs everywhere and pins each platform package', () => {
  assert.equal(manifest.os, undefined);
  assert.equal(manifest.cpu, undefined);
  for (const key of [...linux, ...desktop]) {
    assert.equal(manifest.optionalDependencies[`@sugatoray-ai/bocker-${key}`], manifest.version);
  }
  assert.ok(!manifest.files.some(file => file.startsWith('native')), 'native binaries ship in platform packages');
  assert.ok(manifest.files.includes('bin'));
  assert.ok(manifest.files.includes('scripts/build-linux.sh'));
  assert.ok(manifest.files.includes('scripts/stage-platform-package.cjs'));
  // The source in the tarball builds as it does here: build.rs sets cfg(engine).
  for (const file of ['Cargo.toml', 'Cargo.lock', 'build.rs', 'src', 'scripts/build-desktop.sh', 'scripts/fetch-vfkit.sh', 'scripts/vfkit.pins']) {
    assert.ok(manifest.files.includes(file), file);
  }
});

test('the platform table names every package and planned platform', () => {
  const platform = require(path.join(pkg, 'bin', 'platform.cjs'));
  assert.equal(platform.packageName('linux-arm64'), '@sugatoray-ai/bocker-linux-arm64');
  assert.deepEqual(Object.keys(platform.LINUX), linux);
  assert.deepEqual(platform.LINUX['linux-arm64'], { os: 'linux', cpu: 'arm64', target: 'aarch64-unknown-linux-musl' });
  assert.deepEqual(Object.keys(platform.DESKTOP), desktop);
  assert.deepEqual(platform.DESKTOP['darwin-arm64'], { os: 'darwin', cpu: 'arm64', target: 'aarch64-apple-darwin' });
  assert.deepEqual(platform.DESKTOP['darwin-x64'], { os: 'darwin', cpu: 'x64', target: 'x86_64-apple-darwin' });
  assert.deepEqual(platform.DESKTOP['win32-x64'], { os: 'win32', cpu: 'x64', target: 'x86_64-pc-windows-gnu' });
  assert.deepEqual(platform.DESKTOP['win32-arm64'], { os: 'win32', cpu: 'arm64', target: 'aarch64-pc-windows-gnullvm' });
  assert.deepEqual(Object.keys(platform.PACKAGES), [...linux, ...desktop]);
  assert.deepEqual(platform.VM_PLANNED, []);
  assert.equal(platform.executable('win32-x64'), 'bocker.exe');
  assert.equal(platform.executable('win32-arm64'), 'bocker.exe');
  assert.equal(platform.executable('darwin-arm64'), 'bocker');
});

test('the launcher runs the binary from the installed platform package', { skip: !linux.includes(host) }, (t) => {
  const root = scratch(t);
  const main = installMain(root);
  installPlatform(root, host, 'echo "args:$*"; exit 7');
  const result = launch(main, ['ps', '-a']);
  assert.equal(result.stdout, 'args:ps -a\n');
  assert.equal(result.status, 7);
});

test('the launcher finds a platform package installed globally beside the main package', { skip: !linux.includes(host) }, (t) => {
  // npm install -g ./platform.tgz ./main.tgz puts both in one node_modules.
  const root = scratch(t);
  const main = installMain(root);
  installPlatform(root, host, 'echo sibling');
  assert.ok(fs.existsSync(path.join(root, 'node_modules', '@sugatoray-ai', `bocker-${host}`)));
  assert.equal(launch(main, []).stdout, 'sibling\n');
});

test('a developer checkout prefers native/ inside the main package', { skip: !linux.includes(host) }, (t) => {
  const root = scratch(t);
  const main = installMain(root);
  installPlatform(root, host, 'echo package');
  fakeBinary(path.join(main, 'native', host), 'echo checkout');
  assert.equal(launch(main, []).stdout, 'checkout\n');
});

function installBuildkit(parent, key) {
  const directory = path.join(parent, 'node_modules', '@sugatoray-ai', `bocker-buildkit-${key}`);
  fs.mkdirSync(directory, { recursive: true });
  fs.writeFileSync(path.join(directory, 'package.json'),
    JSON.stringify({ name: `@sugatoray-ai/bocker-buildkit-${key}`, version: manifest.version }));
  return directory;
}

const withoutBuildkit = Object.fromEntries(Object.entries(process.env).filter(([key]) => key !== 'BOCKER_BUILDKIT_PACKAGE'));

test('the launcher tells Bocker where the BuildKit package is', { skip: !linux.includes(host) }, (t) => {
  // npm install -g @sugatoray-ai/bocker-buildkit puts it beside the main package.
  const root = scratch(t);
  const main = installMain(root);
  installPlatform(root, host, 'echo "buildkit:$BOCKER_BUILDKIT_PACKAGE"');
  const buildkit = installBuildkit(root, host);
  assert.equal(launch(main, [], undefined, undefined, withoutBuildkit).stdout, `buildkit:${fs.realpathSync(buildkit)}\n`);
});

test('without the BuildKit package the launcher names none', { skip: !linux.includes(host) }, (t) => {
  const root = scratch(t);
  const main = installMain(root);
  installPlatform(root, host, 'echo "buildkit:${BOCKER_BUILDKIT_PACKAGE-unset}"');
  assert.equal(launch(main, [], undefined, undefined, withoutBuildkit).stdout, 'buildkit:unset\n');
});

test('the launcher keeps a BuildKit package the user named', { skip: !linux.includes(host) }, (t) => {
  const root = scratch(t);
  const main = installMain(root);
  installPlatform(root, host, 'echo "buildkit:$BOCKER_BUILDKIT_PACKAGE"');
  installBuildkit(root, host);
  const env = { ...withoutBuildkit, BOCKER_BUILDKIT_PACKAGE: '/opt/my-buildkit' };
  assert.equal(launch(main, [], undefined, undefined, env).stdout, 'buildkit:/opt/my-buildkit\n');
});

test('a Linux platform without its package says how to reinstall', (t) => {
  const main = installMain(scratch(t));
  const result = launch(main, ['ps'], 'linux', 'arm64');
  assert.equal(result.status, 125);
  assert.match(result.stderr, /@sugatoray-ai\/bocker-linux-arm64 is not installed/);
  assert.match(result.stderr, /--omit=optional/);
  assert.match(result.stderr, /or when it can't download it/);
  assert.match(result.stderr, /install sugatoray-ai-bocker-linux-arm64-[\d.]+\.tgz in the same npm install command/);
});

for (const key of desktop) {
  test(`${key} without its package says how to reinstall`, (t) => {
    const main = installMain(scratch(t));
    const [platform, arch] = key.split('-');
    const result = launch(main, ['run', 'alpine'], platform, arch);
    assert.equal(result.status, 125);
    assert.equal(result.stdout, '');
    assert.ok(result.stderr.includes(`@sugatoray-ai/bocker-${key} is not installed`), result.stderr);
    assert.match(result.stderr, /--omit=optional/);
  });
}

test('the launcher runs a macOS package as it does a Linux one', { skip: process.platform === 'win32' }, (t) => {
  // The darwin packages hold a POSIX executable, like the Linux ones.
  const root = scratch(t);
  const main = installMain(root);
  installPlatform(root, 'darwin-arm64', 'echo "mac:$*"; exit 3');
  const result = launch(main, ['ps'], 'darwin', 'arm64');
  assert.equal(result.stdout, 'mac:ps\n');
  assert.equal(result.status, 3);
});

test('an unknown platform lists the supported ones', (t) => {
  const main = installMain(scratch(t));
  const result = launch(main, [], 'freebsd', 'x64');
  assert.equal(result.status, 125);
  assert.match(result.stderr, /No Bocker build for freebsd-x64\. Bocker runs on linux-x64, linux-arm64, darwin-arm64, darwin-x64, win32-x64 and win32-arm64\./);
});

function stage(root, key) {
  return spawnSync(process.execPath, [path.join(pkg, 'scripts', 'stage-platform-package.cjs'), key], {
    encoding: 'utf8', env: { ...process.env, BOCKER_PACKAGE_ROOT: root },
  });
}

function nativeTree(root, key, version = manifest.version) {
  const native = path.join(root, 'native', key);
  fakeBinary(native, `echo "bocker ${version}"`);
  fs.writeFileSync(path.join(native, 'youki'), '#!/bin/sh\n', { mode: 0o755 });
  fs.writeFileSync(path.join(native, 'youki-LICENSE'), 'Apache-2.0\n');
  fs.copyFileSync(path.join(pkg, 'package.json'), path.join(root, 'package.json'));
  fs.copyFileSync(path.join(pkg, 'THIRD_PARTY.md'), path.join(root, 'THIRD_PARTY.md'));
  fs.cpSync(path.join(pkg, 'licenses'), path.join(root, 'licenses'), { recursive: true });
}

function assertStagedBinary(root, key, file) {
  const source = path.join(root, 'native', key, file);
  const staged = path.join(root, 'npm', key, file);
  assert.deepEqual(fs.readFileSync(staged), fs.readFileSync(source), file);
  if (process.platform !== 'win32') {
    assert.equal(fs.statSync(staged).mode & 0o111, 0o111, `${file} is executable`);
  }
}

test('staging writes a platform package that npm can pack', (t) => {
  const root = scratch(t);
  nativeTree(root, 'linux-arm64');
  const result = stage(root, 'linux-arm64');
  assert.equal(result.status, 0, result.stderr);
  const out = path.join(root, 'npm', 'linux-arm64');
  const staged = JSON.parse(fs.readFileSync(path.join(out, 'package.json'), 'utf8'));
  assert.equal(staged.name, '@sugatoray-ai/bocker-linux-arm64');
  assert.equal(staged.version, manifest.version);
  assert.deepEqual(staged.os, ['linux']);
  assert.deepEqual(staged.cpu, ['arm64']);
  assert.equal(staged.license, manifest.license);
  assert.equal(staged.bin, undefined, 'only the main package installs the command');
  for (const file of ['bocker', 'youki']) {
    assertStagedBinary(root, 'linux-arm64', file);
  }
  assert.ok(fs.existsSync(path.join(out, 'youki-LICENSE')));
  assert.ok(fs.existsSync(path.join(out, 'README.md')));
  const [files, notices] = packed(out);
  assert.deepEqual(files, ['README.md', 'THIRD_PARTY.md', 'bocker', ...notices, 'package.json', 'youki', 'youki-LICENSE'].sort());
  const third = fs.readFileSync(path.join(out, 'THIRD_PARTY.md'), 'utf8');
  assert.ok(!third.includes('](scripts/'), 'the patch is not in the platform package');
  assert.ok(!third.includes('](guest/'), 'the guest package locks are not in the platform package');
  assert.ok(third.includes('](https://github.com/sugatoray/bocker/blob/feat/add_bocker/src/packages/bocker/scripts/youki-rootless.patch)'));
  assert.match(third, /\]\(licenses\/gtmpl-MIT\)/);
});

test('staging refuses a missing runtime', (t) => {
  const root = scratch(t);
  nativeTree(root, 'linux-x64');
  fs.rmSync(path.join(root, 'native', 'linux-x64', 'youki'));
  const result = stage(root, 'linux-x64');
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Missing native\/linux-x64\/youki\. Run scripts\/build-linux\.sh x64 first/);
});

test('staging refuses a binary built for another version', { skip: host !== 'linux-x64' }, (t) => {
  const root = scratch(t);
  nativeTree(root, 'linux-x64', '0.0.0');
  const result = stage(root, 'linux-x64');
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /native\/linux-x64\/bocker reports "bocker 0\.0\.0"/);
});

test('staging refuses platforms without a package', (t) => {
  const result = stage(scratch(t), 'freebsd-x64');
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Unknown platform freebsd-x64\. Choose linux-x64, linux-arm64, darwin-arm64, darwin-x64, win32-x64 or win32-arm64\./);
});

function desktopTree(root, key) {
  const native = path.join(root, 'native', key);
  fs.mkdirSync(native, { recursive: true });
  if (key === host && process.platform === 'win32') {
    // Staging runs the host binary with --version. Windows needs a real executable.
    execFileSync('rustc', ['-', '-o', 'bocker.exe'], {
      cwd: native,
      input: `fn main() { println!("bocker ${manifest.version}"); }`,
    });
  } else if (key.startsWith('win32-')) {
    fs.writeFileSync(path.join(native, 'bocker.exe'), 'MZ');
  } else {
    fakeBinary(native, `echo "bocker ${manifest.version}"`);
    fs.writeFileSync(path.join(native, 'vfkit'), 'vfkit', { mode: 0o755 });
    fs.writeFileSync(path.join(native, 'vfkit-LICENSE'), 'Apache-2.0\n');
  }
  fs.copyFileSync(path.join(pkg, 'package.json'), path.join(root, 'package.json'));
  fs.copyFileSync(path.join(pkg, 'THIRD_PARTY.md'), path.join(root, 'THIRD_PARTY.md'));
  fs.cpSync(path.join(pkg, 'licenses'), path.join(root, 'licenses'), { recursive: true });
}

function packed(out) {
  const options = { cwd: out, encoding: 'utf8' };
  const pack = process.platform === 'win32'
    ? spawnSync('cmd.exe', ['/d', '/s', '/c', 'npm.cmd pack --dry-run --json'], options)
    : spawnSync('npm', ['pack', '--dry-run', '--json'], options);
  assert.ifError(pack.error);
  assert.equal(pack.status, 0, pack.stderr);
  const notices = fs.readdirSync(path.join(pkg, 'licenses')).map(name => `licenses/${name}`);
  return [JSON.parse(pack.stdout)[0].files.map(entry => entry.path).sort(), notices];
}

for (const key of ['darwin-arm64', 'darwin-x64']) {
  test(`staging ${key} bundles vfkit beside bocker`, (t) => {
    const root = scratch(t);
    desktopTree(root, key);
    const result = stage(root, key);
    assert.equal(result.status, 0, result.stderr);
    const out = path.join(root, 'npm', key);
    const staged = JSON.parse(fs.readFileSync(path.join(out, 'package.json'), 'utf8'));
    assert.equal(staged.name, `@sugatoray-ai/bocker-${key}`);
    assert.deepEqual(staged.os, ['darwin']);
    assert.deepEqual(staged.cpu, [key.split('-')[1]]);
    for (const file of ['bocker', 'vfkit']) {
      assertStagedBinary(root, key, file);
    }
    const [files, notices] = packed(out);
    assert.deepEqual(files, ['README.md', 'THIRD_PARTY.md', 'bocker', ...notices, 'package.json', 'vfkit', 'vfkit-LICENSE'].sort());
    assert.match(fs.readFileSync(path.join(out, 'README.md'), 'utf8'), /`bocker` and `vfkit` binaries for darwin/);
  });
}

for (const key of ['win32-x64', 'win32-arm64']) {
  test(`staging ${key} packs bocker.exe`, (t) => {
    const root = scratch(t);
    desktopTree(root, key);
    const result = stage(root, key);
    assert.equal(result.status, 0, result.stderr);
    const out = path.join(root, 'npm', key);
    const staged = JSON.parse(fs.readFileSync(path.join(out, 'package.json'), 'utf8'));
    assert.deepEqual(staged.os, ['win32']);
    assert.deepEqual(staged.cpu, [key.split('-')[1]]);
    assertStagedBinary(root, key, 'bocker.exe');
    const [files, notices] = packed(out);
    assert.deepEqual(files, ['README.md', 'THIRD_PARTY.md', 'bocker.exe', ...notices, 'package.json'].sort());
  });
}

test('staging a desktop package refuses a missing vfkit', (t) => {
  const root = scratch(t);
  desktopTree(root, 'darwin-arm64');
  fs.rmSync(path.join(root, 'native', 'darwin-arm64', 'vfkit'));
  const result = stage(root, 'darwin-arm64');
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Missing native\/darwin-arm64\/vfkit\. Run scripts\/build-desktop\.sh darwin-arm64 first/);
});

test('the desktop build script accepts only the desktop packages', () => {
  const result = spawnSync('sh', [path.join(pkg, 'scripts', 'build-desktop.sh'), 'linux-x64'], { encoding: 'utf8' });
  assert.equal(result.status, 2);
  assert.match(result.stderr, /usage: scripts\/build-desktop\.sh darwin-arm64\|darwin-x64\|win32-x64\|win32-arm64/);
});

test('the desktop build script builds macOS binaries only on a Mac', { skip: process.platform === 'darwin' }, (t) => {
  const root = scratch(t);
  const result = spawnSync('sh', [path.join(pkg, 'scripts', 'build-desktop.sh'), 'darwin-arm64'], {
    encoding: 'utf8', env: { ...process.env, BOCKER_PACKAGE_ROOT: root },
  });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /macOS binaries link against the macOS SDK; build darwin-arm64 on a Mac/);
  assert.ok(!fs.existsSync(path.join(root, 'native')));
});

const sha256 = file => require('node:crypto').createHash('sha256').update(fs.readFileSync(file)).digest('hex');

function vfkitCopies(root) {
  const downloads = path.join(root, 'downloads');
  fs.mkdirSync(downloads);
  const binary = path.join(downloads, 'vfkit');
  const license = path.join(downloads, 'LICENSE');
  fs.writeFileSync(binary, 'a universal vfkit');
  fs.writeFileSync(license, 'Apache License 2.0');
  return { binary, license };
}

function fetchVfkit(root, key, env) {
  return spawnSync('sh', [path.join(pkg, 'scripts', 'fetch-vfkit.sh'), key], {
    encoding: 'utf8', env: { ...process.env, BOCKER_PACKAGE_ROOT: root, ...env },
  });
}

test('the vfkit pin names a release and its digests', () => {
  const pins = fs.readFileSync(path.join(pkg, 'scripts', 'vfkit.pins'), 'utf8');
  assert.match(pins, /^vfkit_version=v0\.6\.4$/m);
  assert.match(pins, /^vfkit=[0-9a-f]{64}$/m);
  assert.match(pins, /^vfkit_license=[0-9a-f]{64}$/m);
});

test('fetching vfkit checks it and puts it beside bocker', (t) => {
  const root = scratch(t);
  const { binary, license } = vfkitCopies(root);
  const pins = path.join(root, 'vfkit.pins');
  fs.writeFileSync(pins, `vfkit_version=v0.6.4\nvfkit=${sha256(binary)}\nvfkit_license=${sha256(license)}\n`);
  const result = fetchVfkit(root, 'darwin-x64', { BOCKER_VFKIT_PINS: pins, BOCKER_VFKIT_BINARY: binary, BOCKER_VFKIT_LICENSE: license });
  assert.equal(result.status, 0, result.stderr);
  const native = path.join(root, 'native', 'darwin-x64');
  assert.equal(fs.readFileSync(path.join(native, 'vfkit'), 'utf8'), 'a universal vfkit');
  assert.equal(fs.readFileSync(path.join(native, 'vfkit-LICENSE'), 'utf8'), 'Apache License 2.0');
  if (process.platform !== 'win32') {
    assert.equal(fs.statSync(path.join(native, 'vfkit')).mode & 0o777, 0o755);
    assert.equal(fs.statSync(path.join(native, 'vfkit-LICENSE')).mode & 0o777, 0o644);
  }
});

test('fetching vfkit refuses a download that does not match its pin', (t) => {
  const root = scratch(t);
  const { binary, license } = vfkitCopies(root);
  const pins = path.join(root, 'vfkit.pins');
  fs.writeFileSync(pins, `vfkit_version=v0.6.4\nvfkit=${'0'.repeat(64)}\nvfkit_license=${sha256(license)}\n`);
  const result = fetchVfkit(root, 'darwin-arm64', { BOCKER_VFKIT_PINS: pins, BOCKER_VFKIT_BINARY: binary, BOCKER_VFKIT_LICENSE: license });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /vfkit v0\.6\.4 does not match its pinned SHA-256/);
  assert.ok(!fs.existsSync(path.join(root, 'native', 'darwin-arm64', 'vfkit')));
});

test('fetching vfkit is only for the macOS packages', (t) => {
  const result = fetchVfkit(scratch(t), 'win32-x64', {});
  assert.equal(result.status, 2);
  assert.match(result.stderr, /usage: scripts\/fetch-vfkit\.sh darwin-arm64\|darwin-x64/);
});

test('the build script accepts only x64 and arm64', () => {
  const result = spawnSync('sh', [path.join(pkg, 'scripts', 'build-linux.sh'), 'riscv64'], { encoding: 'utf8' });
  assert.equal(result.status, 2);
  assert.match(result.stderr, /usage: scripts\/build-linux\.sh x64\|arm64/);
});

function checkPackage(root) {
  return spawnSync(process.execPath, [path.join(pkg, 'scripts', 'check-package.cjs')], {
    encoding: 'utf8', env: { ...process.env, BOCKER_PACKAGE_ROOT: root },
  });
}

function mainTree(root, edit = m => m) {
  fs.mkdirSync(path.join(root, 'bin'));
  for (const file of fs.readdirSync(path.join(pkg, 'bin'))) {
    fs.copyFileSync(path.join(pkg, 'bin', file), path.join(root, 'bin', file));
  }
  fs.writeFileSync(path.join(root, 'package.json'), JSON.stringify(edit(structuredClone(manifest))));
}

test('the prepack check accepts the main package without native binaries', (t) => {
  const root = scratch(t);
  mainTree(root);
  const result = checkPackage(root);
  assert.equal(result.status, 0, result.stderr);
});

test('the prepack check refuses a platform package pinned to another version', (t) => {
  const root = scratch(t);
  mainTree(root, m => { m.optionalDependencies['@sugatoray-ai/bocker-linux-arm64'] = '0.0.1'; return m; });
  const result = checkPackage(root);
  assert.notEqual(result.status, 0);
  assert.ok(result.stderr.includes(`optionalDependencies must pin @sugatoray-ai/bocker-linux-arm64 to ${manifest.version}`), result.stderr);
});

test('the prepack check refuses a manifest without a desktop package', (t) => {
  const root = scratch(t);
  mainTree(root, m => { delete m.optionalDependencies['@sugatoray-ai/bocker-win32-x64']; return m; });
  const result = checkPackage(root);
  assert.notEqual(result.status, 0);
  assert.ok(result.stderr.includes(`optionalDependencies must pin @sugatoray-ai/bocker-win32-x64 to ${manifest.version}`), result.stderr);
});

test('the prepack check refuses a manifest that restricts os or cpu', (t) => {
  const root = scratch(t);
  mainTree(root, m => ({ ...m, os: ['linux'] }));
  const result = checkPackage(root);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /must install on every platform: remove "os"/);
});
