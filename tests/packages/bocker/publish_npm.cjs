'use strict';

// Publishing the npm packages: scripts/publish-npm.cjs and the workflow that
// runs it with trusted publishing.
// Run with: node --test tests/packages/bocker/publish_npm.cjs

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { execFileSync, spawnSync } = require('node:child_process');

const repo = path.resolve(__dirname, '../../..');
const pkg = path.join(repo, 'src/packages/bocker');
const script = path.join(pkg, 'scripts', 'publish-npm.cjs');
const workflowFile = path.join(repo, '.github/workflows/bocker-npm-publish.yml');
const manifest = JSON.parse(fs.readFileSync(path.join(pkg, 'package.json'), 'utf8'));
const version = manifest.version;

const platforms = ['linux-x64', 'linux-arm64', 'darwin-arm64', 'darwin-x64', 'win32-x64', 'win32-arm64'];
const guests = ['darwin-arm64', 'darwin-x64', 'win32-x64', 'win32-arm64'];
// The publish order: every package the others depend on, then @bocker/buildkit,
// then the launcher.
const first = [
  ...platforms.map((key) => `@bocker/${key}`),
  ...guests.map((key) => `@bocker/vm-${key}`),
  '@bocker/buildkit-linux-x64',
  '@bocker/buildkit-linux-arm64',
];
const names = [...first, '@bocker/buildkit', '@sugatoray-ai/bocker'];

test('the root maintenance package must stay private to prevent accidental npm publication', () => {
  const rootManifest = JSON.parse(fs.readFileSync(path.join(repo, 'package.json'), 'utf8'));
  assert.equal(rootManifest.private, true, 'Keep "private": true in the root package.json');
});

function scratch(t) {
  const root = fs.mkdtempSync(path.join(__dirname, 'bocker-publish-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  return root;
}

// The file name npm pack gives a package.
function tarballName(name, v = version) {
  return `${name.replace(/^@/, '').replace('/', '-')}-${v}.tgz`;
}

// A tarball laid out as npm pack writes it: everything under package/.
function tarball(dist, name, v = version, file = tarballName(name, v)) {
  const work = fs.mkdtempSync(path.join(dist, '.work-'));
  fs.mkdirSync(path.join(work, 'package'));
  fs.writeFileSync(path.join(work, 'package', 'package.json'), JSON.stringify({ name, version: v }));
  execFileSync('tar', ['-czf', path.join(dist, file), '-C', work, 'package']);
  fs.rmSync(work, { recursive: true, force: true });
}

function release(t, skip = []) {
  const root = scratch(t);
  const dist = path.join(root, 'dist');
  fs.mkdirSync(dist);
  for (const name of names) if (!skip.includes(name)) tarball(dist, name);
  return { root, dist };
}

// A stand-in npm: logs each call, answers `view` from STANDIN_PUBLISHED and
// fails `publish` for STANDIN_FAIL.
function standinNpm(root) {
  const bin = path.join(root, 'bin');
  fs.mkdirSync(bin);
  const log = path.join(root, 'npm.log');
  fs.writeFileSync(
    path.join(bin, 'npm'),
    `#!/usr/bin/env node
const fs = require('node:fs');
const path = require('node:path');
const args = process.argv.slice(2);
fs.appendFileSync(${JSON.stringify(log)}, JSON.stringify(args) + '\\n');
if (args[0] === 'view') {
  if (process.env.STANDIN_VIEW_ERROR) { console.error('npm error code ETIMEDOUT'); process.exit(1); }
  const published = (process.env.STANDIN_PUBLISHED || '').split(' ').filter(Boolean);
  if (published.includes(args[1])) { console.log(JSON.stringify(args[1].slice(args[1].lastIndexOf('@') + 1))); process.exit(0); }
  console.error('npm error code E404');
  console.error('npm error 404 No match found for version');
  process.exit(1);
}
if (args[0] === 'publish' || (args[0] === 'stage' && args[1] === 'publish')) {
  const file = path.basename(args[0] === 'stage' ? args[2] : args[1]);
  if (process.env.STANDIN_FAIL && file.startsWith(process.env.STANDIN_FAIL)) { console.error('npm error code E403'); process.exit(1); }
  process.exit(0);
}
process.exit(3);
`,
    { mode: 0o755 },
  );
  return { bin, log };
}

function publish(_t, root, args, env = {}) {
  const { bin, log } = standinNpm(root);
  const result = spawnSync(process.execPath, [script, ...args], {
    encoding: 'utf8',
    env: { ...process.env, PATH: `${bin}${path.delimiter}${process.env.PATH}`, ...env },
  });
  const calls = fs.existsSync(log)
    ? fs.readFileSync(log, 'utf8').trim().split('\n').filter(Boolean).map(JSON.parse)
    : [];
  return {
    ...result,
    calls,
    published: calls.filter((call) => call[0] === 'publish'),
    staged: calls.filter((call) => call[0] === 'stage').map((call) => call.slice(1)),
  };
}

function publishedNames(published) {
  return published.map((call) => {
    const file = path.basename(call[1]);
    return names.find((name) => file === tarballName(name));
  });
}

test('a dry run checks every tarball in publish order and publishes nothing for real', (t) => {
  const { root, dist } = release(t);
  const result = publish(t, root, [dist]);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(publishedNames(result.published), names);
  for (const call of result.published) {
    assert.ok(path.isAbsolute(call[1]), 'npm gets a path, not a name it could read as a GitHub repository');
    assert.ok(call.includes('--dry-run'), JSON.stringify(call));
    assert.deepEqual(call.slice(call.indexOf('--tag'), call.indexOf('--tag') + 2), ['--tag', 'latest']);
  }
  assert.match(result.stdout, /Dry run: nothing was published\. Pass --publish to publish, or --stage to stage\./);
});

test('--publish publishes each package with the dist-tag given', (t) => {
  const { root, dist } = release(t);
  const result = publish(t, root, [dist, '--publish', '--tag', 'next']);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(publishedNames(result.published), names);
  for (const call of result.published) {
    assert.ok(!call.includes('--dry-run'), JSON.stringify(call));
    assert.deepEqual(call.slice(call.indexOf('--tag'), call.indexOf('--tag') + 2), ['--tag', 'next']);
  }
});

test('the launcher is published last, after everything it can install', (t) => {
  const { root, dist } = release(t);
  const result = publish(t, root, [dist, '--publish']);
  const order = publishedNames(result.published);
  assert.equal(order.at(-1), '@sugatoray-ai/bocker');
  assert.ok(order.indexOf('@bocker/buildkit') > order.indexOf('@bocker/buildkit-linux-x64'));
  assert.ok(order.indexOf('@bocker/buildkit') > order.indexOf('@bocker/buildkit-linux-arm64'));
});

test('a missing tarball stops it before anything is published', (t) => {
  const { root, dist } = release(t, ['@bocker/win32-arm64']);
  const result = publish(t, root, [dist, '--publish']);
  assert.equal(result.status, 1);
  assert.ok(
    result.stderr.includes(`Missing ${tarballName('@bocker/win32-arm64')} (@bocker/win32-arm64).`),
    result.stderr,
  );
  assert.deepEqual(result.published, []);
});

test('a tarball for another version stops it before anything is published', (t) => {
  const { root, dist } = release(t, ['@bocker/linux-x64']);
  tarball(dist, '@bocker/linux-x64', '0.0.1', tarballName('@bocker/linux-x64'));
  const result = publish(t, root, [dist, '--publish']);
  assert.equal(result.status, 1);
  assert.ok(
    result.stderr.includes(`${tarballName('@bocker/linux-x64')} holds @bocker/linux-x64 0.0.1, not ${version}.`),
    result.stderr,
  );
  assert.deepEqual(result.published, []);
});

test('a tarball that is not one of the packages stops it', (t) => {
  const { root, dist } = release(t);
  tarball(dist, '@bocker/extra');
  const result = publish(t, root, [dist, '--publish']);
  assert.equal(result.status, 1);
  assert.ok(
    result.stderr.includes(`${tarballName('@bocker/extra')} is not one of the packages to publish.`),
    result.stderr,
  );
  assert.deepEqual(result.published, []);
});

test('packages already on the registry are skipped, so a failed run can be rerun', (t) => {
  const { root, dist } = release(t);
  const done = ['@bocker/linux-x64', '@bocker/vm-darwin-arm64'];
  const result = publish(t, root, [dist, '--publish'], {
    STANDIN_PUBLISHED: done.map((name) => `${name}@${version}`).join(' '),
  });
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(
    publishedNames(result.published),
    names.filter((name) => !done.includes(name)),
  );
  assert.ok(result.stdout.includes(`@bocker/linux-x64@${version} is already published; skipping.`), result.stdout);
});

test('a registry error other than not-found stops it', (t) => {
  const { root, dist } = release(t);
  const result = publish(t, root, [dist, '--publish'], { STANDIN_VIEW_ERROR: '1' });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /Can't tell whether @bocker\/linux-x64@\S+ is published/);
  assert.deepEqual(result.published, []);
});

test('a failed publish stops it before the launcher', (t) => {
  const { root, dist } = release(t);
  const result = publish(t, root, [dist, '--publish'], { STANDIN_FAIL: 'bocker-buildkit-linux-x64' });
  assert.equal(result.status, 1);
  assert.ok(result.stderr.includes('npm publish failed for @bocker/buildkit-linux-x64.'), result.stderr);
  const order = publishedNames(result.published);
  assert.equal(order.at(-1), '@bocker/buildkit-linux-x64');
  assert.ok(!order.includes('@sugatoray-ai/bocker'));
});

test('--stage stages every package, launcher last, and says what to approve in which order', (t) => {
  const { root, dist } = release(t);
  const result = publish(t, root, [dist, '--stage', '--tag', 'next']);
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(result.published, [], 'nothing goes live');
  assert.deepEqual(publishedNames(result.staged), names);
  for (const call of result.staged) {
    assert.equal(call[0], 'publish');
    assert.ok(path.isAbsolute(call[1]));
    assert.ok(!call.includes('--dry-run'), JSON.stringify(call));
    assert.deepEqual(call.slice(call.indexOf('--tag'), call.indexOf('--tag') + 2), ['--tag', 'next']);
  }
  const approve = result.stdout.slice(result.stdout.indexOf('Staged'));
  assert.match(approve, /approve these 13 first/i);
  assert.match(approve, /then approve @sugatoray-ai\/bocker@\S+ last/i);
  for (const name of names.slice(0, -1)) assert.ok(approve.includes(`  ${name}@${version}\n`), name);
});

test('--stage skips packages already on the registry', (t) => {
  const { root, dist } = release(t);
  const result = publish(t, root, [dist, '--stage'], { STANDIN_PUBLISHED: `@bocker/darwin-x64@${version}` });
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(
    publishedNames(result.staged),
    names.filter((name) => name !== '@bocker/darwin-x64'),
  );
});

test('--stage stages the rest after a failure, but not the launcher', (t) => {
  const { root, dist } = release(t);
  const result = publish(t, root, [dist, '--stage'], { STANDIN_FAIL: 'bocker-vm-win32-x64' });
  assert.equal(result.status, 1);
  const order = publishedNames(result.staged);
  assert.deepEqual(order, names.slice(0, -1), 'the others are still staged; the launcher is held back');
  assert.ok(result.stderr.includes('npm stage publish failed for @bocker/vm-win32-x64.'), result.stderr);
  assert.ok(result.stderr.includes('@sugatoray-ai/bocker was not staged'), result.stderr);
});

test('--stage and --publish together are refused', (t) => {
  const { root, dist } = release(t);
  const result = publish(t, root, [dist, '--stage', '--publish']);
  assert.equal(result.status, 2);
  assert.match(result.stderr, /usage: node scripts\/publish-npm\.cjs DIR \[--publish \| --stage\] \[--tag TAG\]/);
  assert.deepEqual(result.calls, []);
});

test('it refuses unknown arguments', () => {
  const result = spawnSync(process.execPath, [script, 'dist', '--force'], { encoding: 'utf8' });
  assert.equal(result.status, 2);
  assert.match(result.stderr, /usage: node scripts\/publish-npm\.cjs DIR \[--publish \| --stage\] \[--tag TAG\]/);
});

// The workflow, read as text like the VM image release workflow's tests do.
const workflow = fs.existsSync(workflowFile) ? fs.readFileSync(workflowFile, 'utf8') : '';
function job(name) {
  const start = workflow.indexOf(`\n  ${name}:\n`);
  assert.ok(start >= 0, `job ${name}`);
  const rest = workflow.slice(start + 1);
  const next = rest.slice(1).search(/\n {2}[a-z][a-z0-9-]*:\n/);
  return next < 0 ? rest : rest.slice(0, next + 1);
}

test('the publish workflow runs only by hand, as a dry run unless asked', () => {
  assert.ok(workflow, '.github/workflows/bocker-npm-publish.yml');
  assert.equal(workflow.split('\non:\n')[1].split('\n')[0], '  workflow_dispatch:');
  for (const input of ['vm_run_id:', 'mode:', 'tag:']) assert.ok(workflow.includes(`      ${input}`), input);
  // A dry run unless asked; npm publish is the default way to go live.
  assert.match(workflow, / {6}mode:\n(?: {8}.*\n)*? {8}type: choice\n/);
  assert.match(workflow, / {8}options:\n {10}- dry-run\n {10}- publish\n {10}- stage\n/);
  assert.match(workflow, / {6}mode:\n(?: {8}.*\n)*? {8}default: dry-run\n/);
  assert.match(workflow, /\npermissions:\n {2}contents: read\n/);
});

test('only the publish job can mint an npm identity token', () => {
  assert.equal(workflow.split('id-token: write').length, 2, 'one id-token grant');
  const publishJob = job('publish');
  assert.ok(publishJob.includes('id-token: write'));
  assert.ok(publishJob.includes('environment: npm'));
  assert.ok(publishJob.includes('needs: [linux, macos]'));
  // Trusted publishing needs Node 22.14 or later.
  assert.match(publishJob, /node-version: 24/);
  // Staged publishing needs npm 11.15.0, which also covers trusted publishing.
  assert.ok(publishJob.includes('npm install --global npm@^11.15.0'));
  assert.ok(publishJob.includes('node scripts/publish-npm.cjs'));
  assert.ok(publishJob.includes('publish) flag=--publish'));
  assert.ok(publishJob.includes('stage) flag=--stage'));
  assert.ok(!/NPM_TOKEN|NODE_AUTH_TOKEN/.test(workflow), 'no stored token');
});

test('the workflow builds every package and takes the VM packages and pins from a VM image release run', () => {
  const linuxJob = job('linux');
  for (const step of [
    'build-linux.sh x64',
    'build-linux.sh arm64',
    'fetch-buildkit.sh x64',
    'fetch-buildkit.sh arm64',
    'build-desktop.sh win32-x64',
    'build-desktop.sh win32-arm64',
    'stage-buildkit-package.cjs main',
  ]) {
    assert.ok(linuxJob.includes(step), step);
  }
  assert.ok(job('macos').includes('build-desktop.sh ${{ matrix.key }}'));
  assert.ok(workflow.includes('run-id: ${{ inputs.vm_run_id }}'));
  assert.ok(workflow.includes('name: bocker-vm-npm'));
  assert.ok(workflow.includes('name: bocker-vm-release'));
  assert.ok(workflow.includes('BOCKER_VM_IMAGE_SHA256_'));
});
