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
const platformPackages = path.resolve(pkg, '../../platform-packages');
const { PLANNED } = require(path.join(pkg, 'scripts', 'planned-packages.cjs'));
const licenseFile = path.resolve(pkg, '../../../LICENSE');
const securityFile = path.resolve(pkg, '../../../SECURITY.md');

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
  const directory = path.join(parent, 'node_modules', '@bocker', key);
  fakeBinary(directory, script);
  fs.writeFileSync(
    path.join(directory, 'package.json'),
    JSON.stringify({ name: `@bocker/${key}`, version: manifest.version }),
  );
  return directory;
}

// Run the launcher as if on another platform.
function launch(main, args, platform = process.platform, arch = process.arch, env = process.env) {
  const entry = path.join(main, 'bin', 'bocker.cjs');
  const prelude =
    `Object.defineProperty(process, 'platform', { value: ${JSON.stringify(platform)} });` +
    `Object.defineProperty(process, 'arch', { value: ${JSON.stringify(arch)} });` +
    'require(process.argv[1]);';
  return spawnSync(process.execPath, ['-e', prelude, '--', entry, ...args], { encoding: 'utf8', env });
}

const host = `${process.platform}-${process.arch}`;

test('the main package installs everywhere and pins each platform package', () => {
  assert.equal(manifest.os, undefined);
  assert.equal(manifest.cpu, undefined);
  // npm publishes a scoped package as private unless told otherwise.
  assert.deepEqual(manifest.publishConfig, { access: 'public' });
  for (const key of [...linux, ...desktop]) {
    assert.equal(manifest.optionalDependencies[`@bocker/${key}`], manifest.version);
  }
  assert.ok(!manifest.files.some((file) => file.startsWith('native')), 'native binaries ship in platform packages');
  // The VM image packages are installed on request, so a plain install doesn't download them.
  for (const field of ['dependencies', 'optionalDependencies', 'peerDependencies']) {
    assert.ok(!Object.keys(manifest[field] || {}).some((name) => name.startsWith('@bocker/vm-')), field);
  }
  assert.ok(manifest.files.includes('scripts/stage-vm-package.cjs'));
  assert.ok(manifest.files.includes('bin'));
  assert.ok(manifest.files.includes('scripts/build-linux.sh'));
  assert.ok(manifest.files.includes('scripts/stage-platform-package.cjs'));
  assert.ok(manifest.files.includes('scripts/platform-packages.cjs'));
  // The source in the tarball builds as it does here: build.rs sets cfg(engine).
  for (const file of [
    'Cargo.toml',
    'Cargo.lock',
    'build.rs',
    'src',
    'scripts/build-desktop.sh',
    'scripts/fetch-vfkit.sh',
    'scripts/vfkit.pins',
  ]) {
    assert.ok(manifest.files.includes(file), file);
  }
});

test('every package names its author, repository, homepage and place to report bugs', () => {
  assert.equal(manifest.author, 'Sugato Ray (https://github.com/sugatoray)');
  assert.equal(manifest.homepage, 'https://github.com/sugatoray/bocker#readme');
  assert.deepEqual(manifest.bugs, { url: 'https://github.com/sugatoray/bocker/discussions' });
  assert.deepEqual(manifest.repository, {
    type: 'git',
    url: 'git+https://github.com/sugatoray/bocker.git',
    directory: 'src/packages/bocker',
  });
  for (const folder of fs.readdirSync(platformPackages)) {
    const template = JSON.parse(fs.readFileSync(path.join(platformPackages, folder, 'package.json'), 'utf8'));
    assert.equal(template.author, manifest.author, folder);
    assert.equal(template.homepage, manifest.homepage, folder);
    assert.deepEqual(template.bugs, manifest.bugs, folder);
    const directory = 'src/platform-packages/' + folder;
    assert.deepEqual(template.repository, { ...manifest.repository, directory }, folder);
  }
});

test('every package is Apache-2.0 and carries the repository LICENSE', () => {
  const license = fs.readFileSync(licenseFile);
  assert.match(license.toString(), /Apache License\s+Version 2\.0/);
  assert.equal(manifest.license, 'Apache-2.0');
  assert.deepEqual(fs.readFileSync(path.join(pkg, 'LICENSE')), license, 'src/packages/bocker/LICENSE');
  for (const folder of fs.readdirSync(platformPackages)) {
    const directory = path.join(platformPackages, folder);
    assert.deepEqual(fs.readFileSync(path.join(directory, 'LICENSE')), license, `${folder}/LICENSE`);
    const template = JSON.parse(fs.readFileSync(path.join(directory, 'package.json'), 'utf8'));
    // The VM images hold GPL and other licences, listed in THIRD_PARTY.md.
    // Planned packages, such as QEMU's, carry their own project's licence.
    const expected = folder.startsWith('bocker-vm-')
      ? 'SEE LICENSE IN THIRD_PARTY.md'
      : (PLANNED[folder]?.license ?? 'Apache-2.0');
    assert.equal(template.license, expected, folder);
    assert.ok(
      fs.readFileSync(path.join(directory, '.gitignore'), 'utf8').includes('!/LICENSE'),
      `${folder} tracks LICENSE`,
    );
  }
});

test('every package publishes the repository SECURITY.md', () => {
  const security = fs.readFileSync(securityFile, 'utf8');
  // The copies are read in npm packages and other folders, where relative links break.
  for (const [, target] of security.matchAll(/\]\(([^)]*)\)/g)) assert.match(target, /^https:\/\//);
  const directories = [pkg, ...fs.readdirSync(platformPackages).map((folder) => path.join(platformPackages, folder))];
  assert.equal(directories.length, 14 + Object.keys(PLANNED).length);
  for (const directory of directories) {
    assert.equal(fs.readFileSync(path.join(directory, 'SECURITY.md'), 'utf8'), security, directory);
    // Unlike LICENSE, npm packs SECURITY.md only when "files" lists it.
    const { files } = JSON.parse(fs.readFileSync(path.join(directory, 'package.json'), 'utf8'));
    assert.ok(files.includes('SECURITY.md'), directory);
  }
});

test('every companion package has its own changelog, with the versions of Bocker', () => {
  const versions = (file) =>
    [...fs.readFileSync(file, 'utf8').matchAll(/^## \[(\d.*?)\] - (\S+)/gm)].map((match) => match.slice(1).join(' '));
  const bocker = versions(path.join(pkg, 'CHANGELOG.md'));
  assert.ok(bocker[0].startsWith(`${manifest.version} `), 'Bocker has an entry for this version');
  const url = 'https://github.com/sugatoray/bocker/blob/master/src/packages/bocker/CHANGELOG.md';
  for (const folder of fs.readdirSync(platformPackages)) {
    const file = path.join(platformPackages, folder, 'CHANGELOG.md');
    // A planned package has released no version yet.
    const expected = folder in PLANNED ? [] : bocker;
    assert.deepEqual(versions(file), expected, `${folder}: the versions and dates of Bocker's changelog`);
    const text = fs.readFileSync(file, 'utf8').replace(/\r\n/g, '\n');
    const { name, files } = JSON.parse(fs.readFileSync(path.join(platformPackages, folder, 'package.json'), 'utf8'));
    const top = text.slice(0, text.indexOf('\n## '));
    assert.ok(
      top.includes(`\`${name}\``) && top.includes(`](${url})`),
      `${folder}: names the package and links Bocker's`,
    );
    // The changelog is also shown on npm, where relative links break.
    for (const [, target] of text.matchAll(/\]\(([^)]*)\)/g)) assert.match(target, /^https:\/\//);
    for (const entry of text.split(/^## \[\d.*$/m).slice(1)) assert.ok(entry.trim(), `${folder}: an empty entry`);
    // Unlike LICENSE, npm packs CHANGELOG.md only when "files" lists it.
    assert.ok(files.includes('CHANGELOG.md'), folder);
  }
});

test('every README links the contributing guide', () => {
  const repository = path.resolve(pkg, '../../..');
  assert.ok(fs.existsSync(path.join(repository, 'CONTRIBUTING.md')));
  const top = fs.readFileSync(path.join(repository, 'README.md'), 'utf8');
  assert.ok(top.includes('](CONTRIBUTING.md)'));
  assert.ok(top.includes('](SECURITY.md)'));
  // The package READMEs are also shown on npm, where relative links break.
  const directories = [pkg, ...fs.readdirSync(platformPackages).map((folder) => path.join(platformPackages, folder))];
  for (const directory of directories) {
    const readme = fs.readFileSync(path.join(directory, 'README.md'), 'utf8');
    assert.ok(readme.includes('](https://github.com/sugatoray/bocker/blob/master/CONTRIBUTING.md)'), directory);
    assert.ok(readme.includes('](https://github.com/sugatoray/bocker/discussions)'), directory);
  }
});

test('the platform table names every package and planned platform', () => {
  const platform = require(path.join(pkg, 'bin', 'platform.cjs'));
  assert.equal(platform.packageName('linux-arm64'), '@bocker/linux-arm64');
  assert.deepEqual(Object.keys(platform.LINUX), linux);
  assert.deepEqual(platform.LINUX['linux-arm64'], { os: 'linux', cpu: 'arm64', target: 'aarch64-unknown-linux-musl' });
  assert.deepEqual(Object.keys(platform.DESKTOP), desktop);
  assert.deepEqual(platform.DESKTOP['darwin-arm64'], { os: 'darwin', cpu: 'arm64', target: 'aarch64-apple-darwin' });
  assert.deepEqual(platform.DESKTOP['darwin-x64'], { os: 'darwin', cpu: 'x64', target: 'x86_64-apple-darwin' });
  assert.deepEqual(platform.DESKTOP['win32-x64'], { os: 'win32', cpu: 'x64', target: 'x86_64-pc-windows-gnu' });
  assert.deepEqual(platform.DESKTOP['win32-arm64'], {
    os: 'win32',
    cpu: 'arm64',
    target: 'aarch64-pc-windows-gnullvm',
  });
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

test('the launcher finds a platform package installed globally beside the main package', {
  skip: !linux.includes(host),
}, (t) => {
  // npm install -g ./platform.tgz ./main.tgz puts both in one node_modules.
  const root = scratch(t);
  const main = installMain(root);
  installPlatform(root, host, 'echo sibling');
  assert.ok(fs.existsSync(path.join(root, 'node_modules', '@bocker', host)));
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
  const directory = path.join(parent, 'node_modules', '@bocker', `buildkit-${key}`);
  fs.mkdirSync(directory, { recursive: true });
  fs.writeFileSync(
    path.join(directory, 'package.json'),
    JSON.stringify({ name: `@bocker/buildkit-${key}`, version: manifest.version }),
  );
  return directory;
}

const withoutBuildkit = Object.fromEntries(
  Object.entries(process.env).filter(([key]) => key !== 'BOCKER_BUILDKIT_PACKAGE_PATH'),
);

test('the launcher tells Bocker where the BuildKit package is', { skip: !linux.includes(host) }, (t) => {
  // npm install -g @bocker/buildkit puts it beside the main package.
  const root = scratch(t);
  const main = installMain(root);
  installPlatform(root, host, 'echo "buildkit:$BOCKER_BUILDKIT_PACKAGE_PATH"');
  const buildkit = installBuildkit(root, host);
  assert.equal(
    launch(main, [], undefined, undefined, withoutBuildkit).stdout,
    `buildkit:${fs.realpathSync(buildkit)}\n`,
  );
});

test('without the BuildKit package the launcher names none', { skip: !linux.includes(host) }, (t) => {
  const root = scratch(t);
  const main = installMain(root);
  installPlatform(root, host, 'echo "buildkit:${BOCKER_BUILDKIT_PACKAGE_PATH-unset}"');
  assert.equal(launch(main, [], undefined, undefined, withoutBuildkit).stdout, 'buildkit:unset\n');
});

test('the launcher keeps a BuildKit package the user named', { skip: !linux.includes(host) }, (t) => {
  const root = scratch(t);
  const main = installMain(root);
  installPlatform(root, host, 'echo "buildkit:$BOCKER_BUILDKIT_PACKAGE_PATH"');
  installBuildkit(root, host);
  const env = { ...withoutBuildkit, BOCKER_BUILDKIT_PACKAGE_PATH: '/opt/my-buildkit' };
  assert.equal(launch(main, [], undefined, undefined, env).stdout, 'buildkit:/opt/my-buildkit\n');
});

test('a Linux platform without its package says how to reinstall', (t) => {
  const main = installMain(scratch(t));
  const result = launch(main, ['ps'], 'linux', 'arm64');
  assert.equal(result.status, 125);
  assert.match(result.stderr, /@bocker\/linux-arm64 is not installed/);
  assert.match(result.stderr, /--omit=optional/);
  assert.match(result.stderr, /or when it can't download it/);
  assert.match(result.stderr, /install bocker-linux-arm64-[\d.]+\.tgz in the same npm install command/);
});

for (const key of desktop) {
  test(`${key} without its package says how to reinstall`, (t) => {
    const main = installMain(scratch(t));
    const [platform, arch] = key.split('-');
    const result = launch(main, ['run', 'alpine'], platform, arch);
    assert.equal(result.status, 125);
    assert.equal(result.stdout, '');
    assert.ok(result.stderr.includes(`@bocker/${key} is not installed`), result.stderr);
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

function installGuest(parent, key) {
  const directory = path.join(parent, 'node_modules', '@bocker', `vm-${key}`);
  fs.mkdirSync(directory, { recursive: true });
  fs.writeFileSync(
    path.join(directory, 'package.json'),
    JSON.stringify({ name: `@bocker/vm-${key}`, version: manifest.version }),
  );
  return directory;
}

const withoutGuest = Object.fromEntries(
  Object.entries(process.env).filter(([key]) => key !== 'BOCKER_VM_IMAGE_PACKAGE_PATH'),
);

test('the launcher tells Bocker where the VM image package is', { skip: process.platform === 'win32' }, (t) => {
  // npm install -g @bocker/vm-darwin-arm64 puts it beside the main package.
  const root = scratch(t);
  const main = installMain(root);
  installPlatform(root, 'darwin-arm64', 'echo "guest:$BOCKER_VM_IMAGE_PACKAGE_PATH"');
  const guest = installGuest(root, 'darwin-arm64');
  assert.equal(launch(main, [], 'darwin', 'arm64', withoutGuest).stdout, `guest:${fs.realpathSync(guest)}\n`);
  // A VM package for another platform is not this one.
  fs.rmSync(guest, { recursive: true });
  installGuest(root, 'win32-arm64');
  assert.equal(launch(main, [], 'darwin', 'arm64', withoutGuest).stdout, 'guest:\n');
});

test('the launcher keeps a VM image package the user named', { skip: process.platform === 'win32' }, (t) => {
  const root = scratch(t);
  const main = installMain(root);
  installPlatform(root, 'darwin-x64', 'echo "guest:$BOCKER_VM_IMAGE_PACKAGE_PATH"');
  installGuest(root, 'darwin-x64');
  const result = launch(main, [], 'darwin', 'x64', {
    ...withoutGuest,
    BOCKER_VM_IMAGE_PACKAGE_PATH: '/opt/bocker-vm',
  });
  assert.equal(result.stdout, 'guest:/opt/bocker-vm\n');
});

test('the launcher looks for no VM image package on Linux', { skip: !linux.includes(host) }, (t) => {
  const root = scratch(t);
  const main = installMain(root);
  installPlatform(root, host, 'echo "guest:$BOCKER_VM_IMAGE_PACKAGE_PATH"');
  installGuest(root, host);
  assert.equal(launch(main, [], undefined, undefined, withoutGuest).stdout, 'guest:\n');
});

test('an unknown platform lists the supported ones', (t) => {
  const main = installMain(scratch(t));
  const result = launch(main, [], 'freebsd', 'x64');
  assert.equal(result.status, 125);
  assert.match(
    result.stderr,
    /No Bocker build for freebsd-x64\. Bocker runs on linux-x64, linux-arm64, darwin-arm64, darwin-x64, win32-x64 and win32-arm64\./,
  );
});

function stage(root, key, env = {}) {
  return spawnSync(process.execPath, [path.join(pkg, 'scripts', 'stage-platform-package.cjs'), key], {
    encoding: 'utf8',
    env: { ...process.env, BOCKER_PACKAGE_ROOT_PATH: root, ...env },
  });
}

// A copy of src/packages/bocker's place in the repository, with the
// checked-in src/platform-packages beside it.
function packageTree(t) {
  const top = scratch(t);
  const root = path.join(top, 'src', 'packages', 'bocker');
  fs.mkdirSync(root, { recursive: true });
  const packages = path.join(top, 'src', 'platform-packages');
  fs.cpSync(platformPackages, packages, { recursive: true });
  fs.copyFileSync(licenseFile, path.join(top, 'LICENSE'));
  fs.copyFileSync(securityFile, path.join(top, 'SECURITY.md'));
  return { root, packages };
}

function editTemplate(packages, name, edit) {
  const file = path.join(packages, name, 'package.json');
  fs.writeFileSync(file, `${JSON.stringify(edit(JSON.parse(fs.readFileSync(file, 'utf8'))), null, 2)}\n`);
}

// What scripts/licenses.py writes: one folder per binary, each with a README.md index.
function licenseTree(directory, names) {
  for (const name of names) {
    const folder = path.join(directory, 'licenses', name);
    fs.mkdirSync(path.join(folder, `${name}-1.0`), { recursive: true });
    fs.writeFileSync(path.join(folder, 'README.md'), `# ${name}\n`);
    fs.writeFileSync(path.join(folder, `${name}-1.0`, 'LICENSE'), `${name} licence\n`);
  }
}

// Every file under directory, as relative paths with forward slashes.
function listed(directory) {
  return fs
    .readdirSync(directory, { recursive: true })
    .filter((name) => fs.statSync(path.join(directory, name)).isFile())
    .map((name) => name.split(path.sep).join('/'));
}

function nativeTree(root, key, version = manifest.version) {
  const native = path.join(root, 'native', key);
  fakeBinary(native, `echo "bocker ${version}"`);
  fs.writeFileSync(path.join(native, 'youki'), '#!/bin/sh\n', { mode: 0o755 });
  fs.writeFileSync(path.join(native, 'youki-LICENSE'), 'Apache-2.0\n');
  licenseTree(native, ['bocker', 'youki']);
  fs.copyFileSync(path.join(pkg, 'package.json'), path.join(root, 'package.json'));
  fs.copyFileSync(path.join(pkg, 'THIRD_PARTY.md'), path.join(root, 'THIRD_PARTY.md'));
}

function assertStagedBinary(root, out, key, file) {
  const source = path.join(root, 'native', key, file);
  const staged = path.join(out, file);
  assert.deepEqual(fs.readFileSync(staged), fs.readFileSync(source), file);
  if (process.platform !== 'win32') {
    assert.equal(fs.statSync(staged).mode & 0o111, 0o111, `${file} is executable`);
  }
}

test('staging refuses a package whose changelog has no entry for the version', (t) => {
  const { root, packages } = packageTree(t);
  nativeTree(root, 'linux-arm64');
  const file = path.join(packages, 'bocker-linux-arm64', 'CHANGELOG.md');
  const text = fs.readFileSync(file, 'utf8');
  fs.writeFileSync(file, text.replace(`## [${manifest.version}]`, '## [9.9.9]'));
  const outdated = stage(root, 'linux-arm64');
  assert.equal(outdated.status, 1);
  assert.match(outdated.stderr, /bocker-linux-arm64\/CHANGELOG\.md has no entry for /);
  fs.rmSync(file);
  assert.equal(stage(root, 'linux-arm64').status, 1);
  fs.writeFileSync(file, text);
  const result = stage(root, 'linux-arm64');
  assert.equal(result.status, 0, result.stderr);
  assert.equal(fs.readFileSync(file, 'utf8'), text, 'staging keeps the checked-in changelog');
});

test('staging writes a platform package that npm can pack', (t) => {
  const { root, packages } = packageTree(t);
  nativeTree(root, 'linux-arm64');
  const out = path.join(packages, 'bocker-linux-arm64');
  editTemplate(packages, 'bocker-linux-arm64', (m) => ({ ...m, description: 'Edited by hand', keywords: ['docker'] }));
  const written = fs.readFileSync(path.join(out, 'package.json'), 'utf8');
  const readme = fs.readFileSync(path.join(out, 'README.md'), 'utf8');
  fs.writeFileSync(path.join(out, 'stale-binary'), 'old');
  const result = stage(root, 'linux-arm64');
  assert.equal(result.status, 0, result.stderr);
  assert.equal(
    fs.readFileSync(path.join(out, 'package.json'), 'utf8'),
    written,
    'staging keeps the checked-in manifest',
  );
  assert.equal(fs.readFileSync(path.join(out, 'README.md'), 'utf8'), readme, 'staging keeps the checked-in README');
  assert.ok(!fs.existsSync(path.join(out, 'stale-binary')), 'staging clears earlier output');
  assert.ok(fs.existsSync(path.join(out, '.gitignore')));
  assert.ok(fs.existsSync(path.join(out, 'LICENSE')), 'staging keeps the checked-in LICENSE');
  const staged = JSON.parse(fs.readFileSync(path.join(out, 'package.json'), 'utf8'));
  assert.equal(staged.name, '@bocker/linux-arm64');
  assert.equal(staged.version, manifest.version);
  assert.deepEqual(staged.os, ['linux']);
  assert.deepEqual(staged.cpu, ['arm64']);
  assert.equal(staged.license, manifest.license);
  assert.equal(staged.description, 'Edited by hand');
  assert.equal(staged.bin, undefined, 'only the main package installs the command');
  for (const file of ['bocker', 'youki']) {
    assertStagedBinary(root, out, 'linux-arm64', file);
  }
  assert.ok(fs.existsSync(path.join(out, 'youki-LICENSE')));
  assert.ok(fs.existsSync(path.join(out, 'README.md')));
  const [files, notices] = packed(out, path.join(root, 'native', 'linux-arm64'));
  assert.ok(notices.includes('licenses/youki/README.md'), 'the licence texts are packed');
  assert.deepEqual(
    files,
    [
      'CHANGELOG.md',
      'LICENSE',
      'README.md',
      'SECURITY.md',
      'THIRD_PARTY.md',
      'bocker',
      ...notices,
      'package.json',
      'youki',
      'youki-LICENSE',
    ].sort(),
  );
  const third = fs.readFileSync(path.join(out, 'THIRD_PARTY.md'), 'utf8');
  assert.ok(!third.includes('](scripts/'), 'the patch is not in the platform package');
  assert.ok(!third.includes('](guest/'), 'the VM package locks are not in the platform package');
  assert.ok(
    third.includes(
      '](https://github.com/sugatoray/bocker/blob/feat/add_bocker/src/packages/bocker/scripts/youki-rootless.patch)',
    ),
  );
  assert.match(third, /\]\(licenses\/bocker\/README\.md\)/, 'THIRD_PARTY.md links the packaged licences');
  assert.ok(third.includes('](https://crates.io/crates/gtmpl)'), 'and where they come from');
  assert.ok(third.includes('](https://github.com/seccomp/libseccomp/blob/v2.6.2/LICENSE)'));
  assert.ok(third.includes('](licenses/youki/libseccomp-2.6.2/LICENSE)'));
});

test('staging refuses a platform package without its licence texts', (t) => {
  const { root } = packageTree(t);
  nativeTree(root, 'linux-x64');
  fs.rmSync(path.join(root, 'native', 'linux-x64', 'licenses'), { recursive: true });
  const result = stage(root, 'linux-x64');
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Missing native\/linux-x64\/licenses\. Run scripts\/build-linux\.sh x64 first/);
});

test('staging refuses a package over the size limit', (t) => {
  const { root } = packageTree(t);
  nativeTree(root, 'linux-arm64');
  const result = stage(root, 'linux-arm64', { BOCKER_PACKAGE_SIZE_LIMIT: '100' });
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /src\/platform-packages\/bocker-linux-arm64 holds \d+ bytes, over the 100-byte limit/);
});

test('each package stays under 150 MB, well inside what the npm registry accepts', () => {
  assert.equal(require(path.join(pkg, 'scripts', 'platform-packages.cjs')).MAX_PACKAGE_BYTES, 150_000_000);
});

test('staging refuses a missing runtime', (t) => {
  const { root } = packageTree(t);
  nativeTree(root, 'linux-x64');
  fs.rmSync(path.join(root, 'native', 'linux-x64', 'youki'));
  const result = stage(root, 'linux-x64');
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Missing native\/linux-x64\/youki\. Run scripts\/build-linux\.sh x64 first/);
});

test('staging refuses a binary built for another version', { skip: host !== 'linux-x64' }, (t) => {
  const { root } = packageTree(t);
  nativeTree(root, 'linux-x64', '0.0.0');
  const result = stage(root, 'linux-x64');
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /native\/linux-x64\/bocker reports "bocker 0\.0\.0"/);
});

test('staging refuses platforms without a package', (t) => {
  const result = stage(scratch(t), 'freebsd-x64');
  assert.notEqual(result.status, 0);
  assert.match(
    result.stderr,
    /Unknown platform freebsd-x64\. Choose linux-x64, linux-arm64, darwin-arm64, darwin-x64, win32-x64 or win32-arm64\./,
  );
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
  licenseTree(native, key.startsWith('win32-') ? ['bocker', 'zig'] : ['bocker', 'vfkit']);
  fs.copyFileSync(path.join(pkg, 'package.json'), path.join(root, 'package.json'));
  fs.copyFileSync(path.join(pkg, 'THIRD_PARTY.md'), path.join(root, 'THIRD_PARTY.md'));
}

function packed(out, native) {
  const options = { cwd: out, encoding: 'utf8' };
  const pack =
    process.platform === 'win32'
      ? spawnSync('cmd.exe', ['/d', '/s', '/c', 'npm.cmd pack --dry-run --json'], options)
      : spawnSync('npm', ['pack', '--dry-run', '--json'], options);
  assert.ifError(pack.error);
  assert.equal(pack.status, 0, pack.stderr);
  const notices = native ? listed(path.join(native, 'licenses')).map((name) => `licenses/${name}`) : [];
  return [
    JSON.parse(pack.stdout)[0]
      .files.map((entry) => entry.path)
      .sort(),
    notices,
  ];
}

for (const key of ['darwin-arm64', 'darwin-x64']) {
  test(`staging ${key} bundles vfkit beside bocker`, (t) => {
    const { root, packages } = packageTree(t);
    desktopTree(root, key);
    const result = stage(root, key);
    assert.equal(result.status, 0, result.stderr);
    const out = path.join(packages, `bocker-${key}`);
    const staged = JSON.parse(fs.readFileSync(path.join(out, 'package.json'), 'utf8'));
    assert.equal(staged.name, `@bocker/${key}`);
    assert.deepEqual(staged.os, ['darwin']);
    assert.deepEqual(staged.cpu, [key.split('-')[1]]);
    for (const file of ['bocker', 'vfkit']) {
      assertStagedBinary(root, out, key, file);
    }
    const [files, notices] = packed(out, path.join(root, 'native', key));
    assert.ok(notices.includes('licenses/vfkit/README.md'));
    assert.deepEqual(
      files,
      [
        'CHANGELOG.md',
        'LICENSE',
        'README.md',
        'SECURITY.md',
        'THIRD_PARTY.md',
        'bocker',
        ...notices,
        'package.json',
        'vfkit',
        'vfkit-LICENSE',
      ].sort(),
    );
    assert.match(fs.readFileSync(path.join(out, 'README.md'), 'utf8'), /`bocker` and `vfkit` binaries for darwin/);
  });
}

for (const key of ['win32-x64', 'win32-arm64']) {
  test(`staging ${key} packs bocker.exe`, (t) => {
    const { root, packages } = packageTree(t);
    desktopTree(root, key);
    const result = stage(root, key);
    assert.equal(result.status, 0, result.stderr);
    const out = path.join(packages, `bocker-${key}`);
    const staged = JSON.parse(fs.readFileSync(path.join(out, 'package.json'), 'utf8'));
    assert.deepEqual(staged.os, ['win32']);
    assert.deepEqual(staged.cpu, [key.split('-')[1]]);
    assertStagedBinary(root, out, key, 'bocker.exe');
    const [files, notices] = packed(out, path.join(root, 'native', key));
    assert.ok(notices.includes('licenses/zig/README.md'));
    assert.deepEqual(
      files,
      [
        'CHANGELOG.md',
        'LICENSE',
        'README.md',
        'SECURITY.md',
        'THIRD_PARTY.md',
        'bocker.exe',
        ...notices,
        'package.json',
      ].sort(),
    );
  });
}

test('staging a desktop package refuses a missing vfkit', (t) => {
  const { root } = packageTree(t);
  desktopTree(root, 'darwin-arm64');
  fs.rmSync(path.join(root, 'native', 'darwin-arm64', 'vfkit'));
  const result = stage(root, 'darwin-arm64');
  assert.notEqual(result.status, 0);
  assert.match(
    result.stderr,
    /Missing native\/darwin-arm64\/vfkit\. Run scripts\/build-desktop\.sh darwin-arm64 first/,
  );
});

const keep = '/*\n!/.gitignore\n!/package.json\n!/README.md\n!/CHANGELOG.md\n!/LICENSE\n!/SECURITY.md\n';

test('each platform package is maintained in src/platform-packages', () => {
  const names = fs
    .readdirSync(platformPackages)
    .filter((name) => !name.startsWith('bocker-buildkit') && !name.startsWith('bocker-vm') && !(name in PLANNED))
    .sort();
  assert.deepEqual(names, [...linux, ...desktop].map((key) => `bocker-${key}`).sort());
  for (const key of [...linux, ...desktop]) {
    const directory = path.join(platformPackages, `bocker-${key}`);
    const template = JSON.parse(fs.readFileSync(path.join(directory, 'package.json'), 'utf8'));
    const [os, cpu] = key.split('-');
    assert.equal(template.name, `@bocker/${key}`);
    assert.equal(template.version, manifest.version);
    assert.equal(template.license, manifest.license);
    assert.deepEqual(template.os, [os]);
    assert.deepEqual(template.cpu, [cpu]);
    assert.equal(template.bin, undefined, 'only the main package installs the command');
    assert.deepEqual(template.publishConfig, { access: 'public' });
    const companions = { linux: ['youki', 'youki-LICENSE'], darwin: ['vfkit', 'vfkit-LICENSE'], win32: [] }[os];
    const binary = os === 'win32' ? 'bocker.exe' : 'bocker';
    assert.deepEqual(
      [...template.files].sort(),
      [binary, ...companions, 'CHANGELOG.md', 'SECURITY.md', 'THIRD_PARTY.md', 'licenses'].sort(),
    );
    assert.ok(
      fs
        .readFileSync(path.join(directory, 'README.md'), 'utf8')
        .replace(/\r\n/g, '\n')
        .replace(/^!\[.*\]\(.*\)\n\n/, '') // the banner
        .startsWith(`# @bocker/${key}\n`),
    );
    assert.ok(
      fs.readFileSync(path.join(directory, '.gitignore'), 'utf8').replace(/\r\n/g, '\n').endsWith(keep),
      'only the hand-written files are tracked',
    );
  }
});

// The VM image files each host's driver boots from: vfkit on macOS, WSL2 on Windows.
function vmPayload(key) {
  const [os, cpu] = key.split('-');
  return os === 'darwin' ? [cpu === 'x64' ? 'vmlinuz' : 'Image', 'initramfs.gz'] : ['rootfs.tar.gz'];
}

test('each VM image package is maintained in src/platform-packages', () => {
  const names = fs
    .readdirSync(platformPackages)
    .filter((name) => name.startsWith('bocker-vm'))
    .sort();
  assert.deepEqual(names, desktop.map((key) => `bocker-vm-${key}`).sort());
  for (const key of desktop) {
    const directory = path.join(platformPackages, `bocker-vm-${key}`);
    const template = JSON.parse(fs.readFileSync(path.join(directory, 'package.json'), 'utf8'));
    const [os, cpu] = key.split('-');
    assert.equal(template.name, `@bocker/vm-${key}`);
    assert.equal(template.version, manifest.version);
    assert.equal(template.license, 'SEE LICENSE IN THIRD_PARTY.md');
    assert.deepEqual(template.os, [os]);
    assert.deepEqual(template.cpu, [cpu]);
    assert.equal(template.bin, undefined);
    assert.deepEqual(template.publishConfig, { access: 'public' });
    assert.deepEqual(
      [...template.files].sort(),
      ['manifest.json', ...vmPayload(key), 'CHANGELOG.md', 'SECURITY.md', 'THIRD_PARTY.md', 'licenses'].sort(),
    );
    const readme = fs.readFileSync(path.join(directory, 'README.md'), 'utf8').replace(/\r\n/g, '\n');
    assert.ok(
      readme.replace(/^!\[.*\]\(.*\)\n\n/, '').startsWith(`# @bocker/vm-${key}\n`),
      'the title follows the banner',
    );
    assert.ok(readme.includes('BOCKER_VM_IMAGE_SOURCE_TYPE=npm'), 'the README says how to use it');
    assert.ok(
      fs.readFileSync(path.join(directory, '.gitignore'), 'utf8').replace(/\r\n/g, '\n').endsWith(keep),
      'only the hand-written files are tracked',
    );
  }
});

function digest(body) {
  return require('node:crypto').createHash('sha256').update(body).digest('hex');
}

// build-guest.sh writes the licences of the binaries it adds; the release
// workflow adds the Alpine packages' licences with scripts/licenses.py alpine.
const guestLicenses = ['bocker', 'youki', 'buildkitd', 'buildctl', 'rootlesskit', 'alpine'];

// dist/guest/linux-<arch>/ as scripts/build-guest.sh writes it.
function guestTree(root, arch, { version = manifest.version, platform } = {}) {
  const out = path.join(root, 'dist', 'guest', `linux-${arch}`);
  fs.mkdirSync(out, { recursive: true });
  const files = {
    [arch === 'x64' ? 'vmlinuz' : 'Image']: 'kernel',
    'initramfs.gz': 'initramfs',
    'rootfs.tar.gz': 'rootfs',
  };
  const listed = {};
  for (const [name, body] of Object.entries(files)) {
    fs.writeFileSync(path.join(out, name), body);
    listed[name] = { sha256: digest(body), size: body.length };
  }
  const guestManifest = JSON.stringify(
    { bocker: version, platform: platform || (arch === 'x64' ? 'linux/amd64' : 'linux/arm64'), files: listed },
    null,
    2,
  );
  fs.writeFileSync(path.join(out, 'manifest.json'), guestManifest);
  licenseTree(out, guestLicenses);
  fs.copyFileSync(path.join(pkg, 'package.json'), path.join(root, 'package.json'));
  fs.copyFileSync(path.join(pkg, 'THIRD_PARTY.md'), path.join(root, 'THIRD_PARTY.md'));
  return { out, pin: digest(guestManifest) };
}

function stageGuest(root, key, env = {}) {
  const inherited = Object.fromEntries(
    Object.entries(process.env).filter(([name]) => !name.startsWith('BOCKER_VM_IMAGE_')),
  );
  return spawnSync(process.execPath, [path.join(pkg, 'scripts', 'stage-vm-package.cjs'), key], {
    encoding: 'utf8',
    env: { ...inherited, BOCKER_PACKAGE_ROOT_PATH: root, ...env },
  });
}

for (const key of desktop) {
  test(`staging the ${key} VM image package copies only the files its driver boots from`, (t) => {
    const { root, packages } = packageTree(t);
    const arch = key.split('-')[1];
    const { out: guest, pin } = guestTree(root, arch);
    const out = path.join(packages, `bocker-vm-${key}`);
    const written = fs.readFileSync(path.join(out, 'package.json'), 'utf8');
    fs.writeFileSync(path.join(out, 'stale-file'), 'old');
    const result = stageGuest(root, key, { [`BOCKER_VM_IMAGE_SHA256_${arch.toUpperCase()}`]: pin });
    assert.equal(result.status, 0, result.stderr);
    assert.equal(
      fs.readFileSync(path.join(out, 'package.json'), 'utf8'),
      written,
      'staging keeps the checked-in manifest',
    );
    assert.ok(!fs.existsSync(path.join(out, 'stale-file')), 'staging clears earlier output');
    for (const file of ['manifest.json', ...vmPayload(key)]) {
      assert.deepEqual(fs.readFileSync(path.join(out, file)), fs.readFileSync(path.join(guest, file)), file);
    }
    const notice = fs.readFileSync(path.join(out, 'THIRD_PARTY.md'), 'utf8');
    assert.match(notice, /GPL-2\.0/);
    assert.ok(
      notice.includes(
        `https://github.com/sugatoray/bocker/releases/download/bocker-v${manifest.version}/bocker-vm-sources.tar`,
      ),
      notice,
    );
    assert.ok(!notice.includes('](guest/'), 'links to files in the main package are absolute');
    assert.ok(
      notice.includes('in a discussion at https://github.com/sugatoray/bocker/discussions'),
      'the source offer',
    );
    for (const name of guestLicenses) {
      assert.ok(notice.includes(`](licenses/${name}/README.md)`), `THIRD_PARTY.md links licenses/${name}`);
    }
    assert.ok(notice.includes('](https://github.com/youki-dev/youki/blob/v0.8.0/LICENSE)'), 'and the licence sources');
    assert.match(notice, /three years/, 'with a written offer of the sources');
    const notices = listed(path.join(guest, 'licenses')).map((name) => `licenses/${name}`);
    const [files] = packed(out);
    assert.deepEqual(
      files,
      [
        'CHANGELOG.md',
        'LICENSE',
        'README.md',
        'SECURITY.md',
        'THIRD_PARTY.md',
        'manifest.json',
        'package.json',
        ...notices,
        ...vmPayload(key),
      ].sort(),
    );
  });
}

test('staging a VM image package refuses a guest build without licence texts', (t) => {
  const { root } = packageTree(t);
  const { out: guest, pin } = guestTree(root, 'x64');
  fs.rmSync(path.join(guest, 'licenses', 'alpine'), { recursive: true });
  let result = stageGuest(root, 'win32-x64', { BOCKER_VM_IMAGE_SHA256_X64: pin });
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /Missing dist\/guest\/linux-x64\/licenses\/alpine\. Run scripts\/licenses\.py alpine/);
  fs.rmSync(path.join(guest, 'licenses'), { recursive: true });
  result = stageGuest(root, 'win32-x64', { BOCKER_VM_IMAGE_SHA256_X64: pin });
  assert.notEqual(result.status, 0);
  assert.match(
    result.stderr,
    /Missing dist\/guest\/linux-x64\/licenses\/bocker\. Run scripts\/build-guest\.sh x64 first/,
  );
});

test('staging a VM image package refuses one over the size limit', (t) => {
  const { root } = packageTree(t);
  const { pin } = guestTree(root, 'arm64');
  const result = stageGuest(root, 'darwin-arm64', {
    BOCKER_VM_IMAGE_SHA256_ARM64: pin,
    BOCKER_PACKAGE_SIZE_LIMIT: '50',
  });
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /bocker-vm-darwin-arm64 holds \d+ bytes, over the 50-byte limit/);
});

test('staging a VM image package refuses a platform without a VM', (t) => {
  const { root } = packageTree(t);
  guestTree(root, 'x64');
  const result = stageGuest(root, 'linux-x64');
  assert.notEqual(result.status, 0);
  assert.match(
    result.stderr,
    /Unknown platform linux-x64\. Choose darwin-arm64, darwin-x64, win32-x64 or win32-arm64\./,
  );
});

test('staging a VM image package refuses a missing guest build', (t) => {
  const { root } = packageTree(t);
  guestTree(root, 'x64');
  const result = stageGuest(root, 'darwin-arm64');
  assert.notEqual(result.status, 0);
  assert.ok(
    result.stderr.includes('Missing dist/guest/linux-arm64/manifest.json. Run scripts/build-guest.sh arm64 first.'),
    result.stderr,
  );
});

test('staging a VM image package refuses files that differ from the manifest', (t) => {
  const { root } = packageTree(t);
  const { out } = guestTree(root, 'x64');
  fs.writeFileSync(path.join(out, 'rootfs.tar.gz'), 'rootfz');
  const result = stageGuest(root, 'win32-x64');
  assert.notEqual(result.status, 0);
  assert.ok(
    result.stderr.includes('dist/guest/linux-x64/rootfs.tar.gz does not match its manifest.json.'),
    result.stderr,
  );
});

test('staging a VM image package refuses a guest for another version or platform', (t) => {
  const { root } = packageTree(t);
  guestTree(root, 'x64', { version: '0.0.1' });
  let result = stageGuest(root, 'win32-x64');
  assert.notEqual(result.status, 0);
  assert.ok(
    result.stderr.includes(`dist/guest/linux-x64/manifest.json is for Bocker 0.0.1, not ${manifest.version}.`),
    result.stderr,
  );
  guestTree(root, 'x64', { platform: 'linux/arm64' });
  result = stageGuest(root, 'win32-x64');
  assert.notEqual(result.status, 0);
  assert.ok(
    result.stderr.includes('dist/guest/linux-x64/manifest.json is for linux/arm64, not linux/amd64.'),
    result.stderr,
  );
});

test('staging a VM image package refuses a guest other than the pinned one', (t) => {
  const { root } = packageTree(t);
  const { pin } = guestTree(root, 'arm64');
  const wrong = '0'.repeat(64);
  const result = stageGuest(root, 'darwin-arm64', { BOCKER_VM_IMAGE_SHA256_ARM64: wrong });
  assert.notEqual(result.status, 0);
  assert.ok(
    result.stderr.includes(
      `dist/guest/linux-arm64/manifest.json has SHA-256 ${pin}, but BOCKER_VM_IMAGE_SHA256_ARM64 is ${wrong}.`,
    ),
    result.stderr,
  );
});

test('staging a VM image package refuses a manifest for another platform', (t) => {
  const { root, packages } = packageTree(t);
  guestTree(root, 'x64');
  editTemplate(packages, 'bocker-vm-darwin-x64', (m) => ({ ...m, os: ['win32'] }));
  const result = stageGuest(root, 'darwin-x64');
  assert.notEqual(result.status, 0);
  assert.ok(
    result.stderr.includes('src/platform-packages/bocker-vm-darwin-x64/package.json: "os" must be ["darwin"].'),
    result.stderr,
  );
});

test('the BuildKit pins are read from a checkout with CRLF line endings', (t) => {
  const { readPins } = require(path.join(pkg, 'scripts', 'platform-packages.cjs'));
  const file = path.join(scratch(t), 'buildkit.pins');
  fs.writeFileSync(file, '# pins\r\nbuildkit_version=0.29.0\r\nrootlesskit_version=2.3.6\r\n');
  assert.deepEqual(readPins(file), { buildkit_version: '0.29.0', rootlesskit_version: '2.3.6' });
});

test('staging refuses a platform package that is not checked in', (t) => {
  const { root, packages } = packageTree(t);
  nativeTree(root, 'linux-x64');
  fs.rmSync(path.join(packages, 'bocker-linux-x64'), { recursive: true });
  const result = stage(root, 'linux-x64');
  assert.notEqual(result.status, 0);
  assert.ok(result.stderr.includes('Missing src/platform-packages/bocker-linux-x64/package.json.'), result.stderr);
});

test('staging refuses a manifest that the sync script has not updated', (t) => {
  const { root, packages } = packageTree(t);
  nativeTree(root, 'linux-x64');
  editTemplate(packages, 'bocker-linux-x64', (m) => ({ ...m, version: '0.0.1' }));
  const result = stage(root, 'linux-x64');
  assert.notEqual(result.status, 0);
  assert.ok(
    result.stderr.includes(
      `src/platform-packages/bocker-linux-x64/package.json: "version" must be ${JSON.stringify(manifest.version)}. Run node scripts/sync-platform-packages.cjs.`,
    ),
    result.stderr,
  );
});

test('staging refuses a manifest for another platform', (t) => {
  const { root, packages } = packageTree(t);
  nativeTree(root, 'linux-arm64');
  editTemplate(packages, 'bocker-linux-arm64', (m) => ({ ...m, cpu: ['x64'] }));
  const result = stage(root, 'linux-arm64');
  assert.notEqual(result.status, 0);
  assert.ok(
    result.stderr.includes('src/platform-packages/bocker-linux-arm64/package.json: "cpu" must be ["arm64"].'),
    result.stderr,
  );
});

test('staging refuses a manifest that leaves out a binary', (t) => {
  const { root, packages } = packageTree(t);
  nativeTree(root, 'linux-arm64');
  editTemplate(packages, 'bocker-linux-arm64', (m) => ({ ...m, files: m.files.filter((file) => file !== 'youki') }));
  const result = stage(root, 'linux-arm64');
  assert.notEqual(result.status, 0);
  assert.ok(
    result.stderr.includes(
      'src/platform-packages/bocker-linux-arm64/package.json: "files" must list bocker, youki, youki-LICENSE, CHANGELOG.md, SECURITY.md, THIRD_PARTY.md and licenses.',
    ),
    result.stderr,
  );
});

function sync(root, ...args) {
  return spawnSync(process.execPath, [path.join(pkg, 'scripts', 'sync-platform-packages.cjs'), ...args], {
    encoding: 'utf8',
    env: { ...process.env, ...(root ? { BOCKER_PACKAGE_ROOT_PATH: root } : {}) },
  });
}

test('the checked-in platform packages match the main package', () => {
  const result = sync(undefined, '--check');
  assert.equal(result.status, 0, result.stderr);
});

test('syncing copies the shared fields and keeps the hand-written ones', (t) => {
  const { root, packages } = packageTree(t);
  fs.mkdirSync(path.join(root, 'scripts'));
  fs.copyFileSync(path.join(pkg, 'scripts', 'buildkit.pins'), path.join(root, 'scripts', 'buildkit.pins'));
  const main = structuredClone(manifest);
  main.version = '9.9.9';
  main.author = 'Jane Doe <jane@example.com>';
  main.repository = { type: 'git', url: 'git+https://github.com/sugatoray/bocker.git' };
  delete main.homepage;
  fs.writeFileSync(path.join(root, 'package.json'), `${JSON.stringify(main, null, 2)}\n`);
  editTemplate(packages, 'bocker-darwin-arm64', (m) => ({
    ...m,
    description: 'Written by hand',
    homepage: 'https://example.com/stale',
  }));
  fs.rmSync(path.join(packages, 'bocker-win32-x64', 'LICENSE'));
  fs.writeFileSync(path.join(packages, 'bocker-vm-win32-x64', 'LICENSE'), 'stale\n');
  fs.rmSync(path.join(packages, 'bocker-buildkit', 'SECURITY.md'));
  fs.writeFileSync(path.join(packages, 'bocker-linux-x64', 'SECURITY.md'), 'stale\n');

  const check = sync(root, '--check');
  assert.equal(check.status, 1);
  assert.ok(
    check.stderr.includes('src/platform-packages/bocker-darwin-arm64/package.json is out of date.'),
    check.stderr,
  );
  assert.ok(check.stderr.includes('src/packages/bocker/package.json is out of date.'), check.stderr);
  for (const file of [
    'src/packages/bocker/LICENSE',
    'src/platform-packages/bocker-win32-x64/LICENSE',
    'src/platform-packages/bocker-vm-win32-x64/LICENSE',
    'src/packages/bocker/SECURITY.md',
    'src/platform-packages/bocker-buildkit/SECURITY.md',
    'src/platform-packages/bocker-linux-x64/SECURITY.md',
  ]) {
    assert.ok(check.stderr.includes(`${file} is out of date.`), check.stderr);
  }
  assert.ok(!fs.existsSync(path.join(packages, 'bocker-win32-x64', 'LICENSE')), '--check writes nothing');
  const result = sync(root);
  assert.equal(result.status, 0, result.stderr);

  const synced = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
  for (const key of [...linux, ...desktop]) {
    assert.equal(synced.optionalDependencies[`@bocker/${key}`], '9.9.9');
    const template = JSON.parse(fs.readFileSync(path.join(packages, `bocker-${key}`, 'package.json'), 'utf8'));
    assert.equal(Object.keys(template)[0], 'name');
    assert.equal(template.version, '9.9.9');
    assert.equal(template.author, main.author);
    assert.deepEqual(template.repository, { ...main.repository, directory: 'src/platform-packages/bocker-' + key });
    assert.equal(template.license, main.license);
    assert.equal(template.homepage, undefined, 'a shared field the main package lacks is removed');
  }
  for (const key of desktop) {
    const template = JSON.parse(fs.readFileSync(path.join(packages, `bocker-vm-${key}`, 'package.json'), 'utf8'));
    assert.equal(template.version, '9.9.9');
    assert.equal(template.author, main.author);
    assert.equal(template.license, 'SEE LICENSE IN THIRD_PARTY.md', 'the VM image keeps its own licences');
    assert.equal(synced.optionalDependencies[`@bocker/vm-${key}`], undefined);
  }
  const license = fs.readFileSync(licenseFile);
  const security = fs.readFileSync(securityFile);
  assert.deepEqual(fs.readFileSync(path.join(root, 'LICENSE')), license);
  assert.deepEqual(fs.readFileSync(path.join(root, 'SECURITY.md')), security);
  for (const folder of fs.readdirSync(packages)) {
    assert.deepEqual(fs.readFileSync(path.join(packages, folder, 'LICENSE')), license, folder);
    assert.deepEqual(fs.readFileSync(path.join(packages, folder, 'SECURITY.md')), security, folder);
  }
  const edited = JSON.parse(fs.readFileSync(path.join(packages, 'bocker-darwin-arm64', 'package.json'), 'utf8'));
  assert.equal(edited.description, 'Written by hand');
  const again = sync(root, '--check');
  assert.equal(again.status, 0, again.stderr);
});

test('the desktop build script accepts only the desktop packages', () => {
  const result = spawnSync('sh', [path.join(pkg, 'scripts', 'build-desktop.sh'), 'linux-x64'], { encoding: 'utf8' });
  assert.equal(result.status, 2);
  assert.match(result.stderr, /usage: scripts\/build-desktop\.sh darwin-arm64\|darwin-x64\|win32-x64\|win32-arm64/);
});

test('the desktop build script builds macOS binaries only on a Mac', { skip: process.platform === 'darwin' }, (t) => {
  const root = scratch(t);
  const result = spawnSync('sh', [path.join(pkg, 'scripts', 'build-desktop.sh'), 'darwin-arm64'], {
    encoding: 'utf8',
    env: { ...process.env, BOCKER_PACKAGE_ROOT_PATH: root },
  });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /macOS binaries link against the macOS SDK; build darwin-arm64 on a Mac/);
  assert.ok(!fs.existsSync(path.join(root, 'native')));
});

const sha256 = (file) => require('node:crypto').createHash('sha256').update(fs.readFileSync(file)).digest('hex');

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
      "out = pathlib.Path(args[1] if args[0] == 'zig' else args[2])",
      'out.mkdir(parents=True, exist_ok=True)',
      "(out / 'README.md').write_text('# ' + out.name + '\\n')",
    ].join('\n')}\n`,
  );
  return { stub, log };
}

test('the build scripts write the licence texts of everything in their binaries', () => {
  const linuxBuild = fs.readFileSync(path.join(pkg, 'scripts', 'build-linux.sh'), 'utf8');
  assert.match(linuxBuild, /"\$licenses" rust "\$project\/Cargo\.toml" "\$target" "\$destination\/licenses\/bocker"/);
  assert.match(
    linuxBuild,
    /rust "\$staging\/source\/Cargo\.toml" "\$target" "\$destination\/licenses\/youki" --package youki --features v2,seccomp/,
  );
  assert.match(
    linuxBuild,
    /--extra libseccomp 2\.6\.2 LGPL-2\.1-only https:\/\/raw\.githubusercontent\.com\/seccomp\/libseccomp\/v2\.6\.2\/LICENSE [0-9a-f]{64}/,
  );
  const desktopBuild = fs.readFileSync(path.join(pkg, 'scripts', 'build-desktop.sh'), 'utf8');
  assert.match(desktopBuild, /rust "\$project\/Cargo\.toml" "\$target" "\$destination\/licenses\/bocker"/);
  assert.match(desktopBuild, /zig "\$destination\/licenses\/zig" --target "\$target"/);
  assert.ok(manifest.files.includes('scripts/licenses.py'), 'the build scripts in the main package can run it');
  assert.ok(!manifest.files.includes('licenses'), 'the main package holds no binaries, so no licence texts');
});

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
    encoding: 'utf8',
    env: { ...process.env, BOCKER_PACKAGE_ROOT_PATH: root, ...env },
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
  const { stub, log } = licensesStub(root);
  const result = fetchVfkit(root, 'darwin-x64', {
    BOCKER_VFKIT_PINS_PATH: pins,
    BOCKER_VFKIT_BINARY_PATH: binary,
    BOCKER_VFKIT_LICENSE_PATH: license,
    BOCKER_LICENSES_PY_PATH: stub,
  });
  assert.equal(result.status, 0, result.stderr);
  const native = path.join(root, 'native', 'darwin-x64');
  // The script joins paths with "/" and Python on Windows writes CRLF.
  const out = `${root}/native/darwin-x64`;
  assert.equal(
    fs.readFileSync(log, 'utf8').replace(/\r\n/g, '\n'),
    `go ${out}/vfkit ${out}/licenses/vfkit --source https://github.com/crc-org/vfkit/tree/v0.6.4\n`,
  );
  assert.ok(fs.existsSync(path.join(native, 'licenses', 'vfkit', 'README.md')));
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
  const result = fetchVfkit(root, 'darwin-arm64', {
    BOCKER_VFKIT_PINS_PATH: pins,
    BOCKER_VFKIT_BINARY_PATH: binary,
    BOCKER_VFKIT_LICENSE_PATH: license,
  });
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
    encoding: 'utf8',
    env: { ...process.env, BOCKER_PACKAGE_ROOT_PATH: root },
  });
}

function mainTree(root, edit = (m) => m) {
  fs.mkdirSync(path.join(root, 'bin'));
  for (const file of fs.readdirSync(path.join(pkg, 'bin'))) {
    fs.copyFileSync(path.join(pkg, 'bin', file), path.join(root, 'bin', file));
  }
  fs.writeFileSync(path.join(root, 'package.json'), JSON.stringify(edit(structuredClone(manifest))));
  fs.copyFileSync(licenseFile, path.join(root, 'LICENSE'));
  fs.copyFileSync(securityFile, path.join(root, 'SECURITY.md'));
}

test('the prepack check accepts the main package without native binaries', (t) => {
  const root = scratch(t);
  mainTree(root);
  const result = checkPackage(root);
  assert.equal(result.status, 0, result.stderr);
});

test('the prepack check refuses a platform package pinned to another version', (t) => {
  const root = scratch(t);
  mainTree(root, (m) => {
    m.optionalDependencies['@bocker/linux-arm64'] = '0.0.1';
    return m;
  });
  const result = checkPackage(root);
  assert.notEqual(result.status, 0);
  assert.ok(
    result.stderr.includes(`optionalDependencies must pin @bocker/linux-arm64 to ${manifest.version}`),
    result.stderr,
  );
});

test('the prepack check refuses a manifest without a desktop package', (t) => {
  const root = scratch(t);
  mainTree(root, (m) => {
    delete m.optionalDependencies['@bocker/win32-x64'];
    return m;
  });
  const result = checkPackage(root);
  assert.notEqual(result.status, 0);
  assert.ok(
    result.stderr.includes(`optionalDependencies must pin @bocker/win32-x64 to ${manifest.version}`),
    result.stderr,
  );
});

test('the prepack check refuses a VM image package as a dependency', (t) => {
  const root = scratch(t);
  mainTree(root, (m) => {
    m.optionalDependencies['@bocker/vm-darwin-arm64'] = m.version;
    return m;
  });
  const result = checkPackage(root);
  assert.notEqual(result.status, 0);
  assert.ok(
    result.stderr.includes(
      '@bocker/vm-darwin-arm64 must not be a dependency: users install the VM image package on request.',
    ),
    result.stderr,
  );
});

test('the prepack check refuses a main package that is not published as public', (t) => {
  for (const edit of [
    (m) => {
      delete m.publishConfig;
      return m;
    },
    (m) => ({ ...m, publishConfig: { access: 'restricted' } }),
  ]) {
    const root = scratch(t);
    mainTree(root, edit);
    const result = checkPackage(root);
    assert.notEqual(result.status, 0);
    assert.ok(
      result.stderr.includes('The main package must be public: set "publishConfig": { "access": "public" }.'),
      result.stderr,
    );
  }
});

test('the prepack check refuses a main package without its LICENSE or SECURITY.md', (t) => {
  for (const file of ['LICENSE', 'SECURITY.md']) {
    const root = scratch(t);
    mainTree(root);
    fs.rmSync(path.join(root, file));
    const result = checkPackage(root);
    assert.notEqual(result.status, 0);
    assert.ok(result.stderr.includes(`Missing ${file}.`), result.stderr);
  }
});

test('the prepack check refuses a manifest that restricts os or cpu', (t) => {
  const root = scratch(t);
  mainTree(root, (m) => ({ ...m, os: ['linux'] }));
  const result = checkPackage(root);
  assert.notEqual(result.status, 0);
  assert.match(result.stderr, /must install on every platform: remove "os"/);
});
