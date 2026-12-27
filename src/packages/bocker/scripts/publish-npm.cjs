'use strict';

// Publish a release's npm tarballs in dependency order: the platform, guest
// image and BuildKit platform packages, then @bocker/buildkit, then the
// launcher, so a fresh install always finds what the launcher names. DIR
// holds the 14 tarballs `npm pack` wrote. Every tarball is checked first (no
// missing, extra or other-version ones); a package already on the registry is
// skipped, so a run that failed half way can be run again. Without --publish
// or --stage it is a dry run (`npm publish --dry-run`).
// --publish runs `npm publish`: each version is live at once, and a failure
// stops the run before the launcher.
// --stage runs `npm stage publish` (npm 11.15.0 or later): nothing goes live
// until a maintainer approves each staged version with 2FA on npmjs.com or with
// `npm stage approve`, so it stages every package even after a failure, but
// stages the launcher only if all the others are staged or published, and
// prints the order to approve them in (the launcher last).
// Authentication is npm's: trusted publishing in the bocker-npm-publish
// workflow, or `npm login` by hand.
// Usage:
//   node scripts/publish-npm.cjs DIR [--publish | --stage] [--tag TAG]
// BOCKER_PACKAGE_ROOT_PATH overrides the package directory (used by tests).

const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const { DESKTOP, LINUX, PACKAGES, SCOPE, packageName } = require('../bin/platform.cjs');

const USAGE = 'usage: node scripts/publish-npm.cjs DIR [--publish | --stage] [--tag TAG]';

function parse(args) {
  const options = { dir: null, publish: false, stage: false, tag: 'latest' };
  for (let i = 0; i < args.length; i++) {
    const arg = args[i];
    if (arg === '--publish') options.publish = true;
    else if (arg === '--stage') options.stage = true;
    else if (arg === '--tag' && args[i + 1] && !args[i + 1].startsWith('-')) options.tag = args[++i];
    else if (!arg.startsWith('-') && options.dir === null) options.dir = arg;
    else return null;
  }
  if (options.dir === null || (options.publish && options.stage)) return null;
  return options;
}

const options = parse(process.argv.slice(2));
if (!options) {
  console.error(USAGE);
  process.exit(2);
}

const root = process.env.BOCKER_PACKAGE_ROOT_PATH || path.resolve(__dirname, '..');
const main = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
const version = main.version;

// Dependencies first, the launcher last.
const order = [
  ...Object.keys(PACKAGES).map(packageName),
  ...Object.keys(DESKTOP).map((key) => `${SCOPE}/guest-${key}`),
  ...Object.keys(LINUX).map((key) => `${SCOPE}/buildkit-${key}`),
  `${SCOPE}/buildkit`,
  main.name,
];

function fail(message) {
  console.error(message);
  process.exit(1);
}

// The file name `npm pack` gives a package.
function tarballName(name) {
  return `${name.replace(/^@/, '').replace('/', '-')}-${version}.tgz`;
}

// The manifest inside a tarball, as npm pack lays it out under package/.
function packed(file) {
  const result = spawnSync('tar', ['-xzOf', file, 'package/package.json'], { encoding: 'utf8' });
  if (result.status !== 0) fail(`Can't read package/package.json from ${path.basename(file)}: ${result.stderr.trim()}`);
  return JSON.parse(result.stdout);
}

const dir = path.resolve(options.dir);
if (!fs.existsSync(dir)) fail(`Missing ${options.dir}.`);
const found = new Map();
const problems = [];
for (const file of fs
  .readdirSync(dir)
  .filter((entry) => entry.endsWith('.tgz'))
  .sort()) {
  const { name, version: packedVersion } = packed(path.join(dir, file));
  if (!order.includes(name)) problems.push(`${file} is not one of the packages to publish.`);
  else if (packedVersion !== version) problems.push(`${file} holds ${name} ${packedVersion}, not ${version}.`);
  else if (file !== tarballName(name)) problems.push(`${file} holds ${name}; expected ${tarballName(name)}.`);
  else found.set(name, path.join(dir, file));
}
for (const name of order) {
  if (!found.has(name) && !problems.some((problem) => problem.startsWith(`${tarballName(name)} `))) {
    problems.push(`Missing ${tarballName(name)} (${name}).`);
  }
}
if (problems.length) fail(problems.join('\n'));

// Whether name@version is on the registry: true, false, or a stop on any
// error other than npm's not-found.
function published(name) {
  const spec = `${name}@${version}`;
  const result = spawnSync('npm', ['view', spec, 'version', '--json'], { encoding: 'utf8' });
  if (result.status === 0 && result.stdout.trim()) return true;
  if (/\bE404\b/.test(result.stderr) || (result.status === 0 && !result.stdout.trim())) return false;
  fail(`Can't tell whether ${spec} is published: ${result.stderr.trim() || `npm exited with ${result.status}`}`);
}

const launcher = main.name;
const failed = [];
for (const name of order) {
  if (published(name)) {
    console.log(`${name}@${version} is already published; skipping.`);
    continue;
  }
  const file = found.get(name);
  if (options.stage) {
    if (name === launcher && failed.length) {
      console.error(`${launcher} was not staged, because ${failed.join(', ')} failed. Fix that and run this again.`);
      break;
    }
    console.log(`Staging ${name}@${version} (${path.basename(file)})`);
    const result = spawnSync('npm', ['stage', 'publish', file, '--tag', options.tag], { stdio: 'inherit' });
    if (result.status !== 0) {
      // Nothing staged is live, so stage the rest and report this at the end.
      console.error(
        `npm stage publish failed for ${name}. If that version is already staged, approve or reject it instead.`,
      );
      failed.push(name);
    }
    continue;
  }
  const args = ['publish', file, '--tag', options.tag];
  if (!options.publish) args.push('--dry-run');
  console.log(`${options.publish ? 'Publishing' : 'Checking'} ${name}@${version} (${path.basename(file)})`);
  const result = spawnSync('npm', args, { stdio: 'inherit' });
  if (result.status !== 0)
    fail(`npm publish failed for ${name}. Fix it and run this again: published packages are skipped.`);
}
if (options.stage) {
  if (failed.length) process.exit(1);
  const dependencies = order.filter((name) => name !== launcher);
  console.log(
    [
      `Staged ${launcher}@${version} and its packages. Nothing is live until a maintainer approves them with 2FA,`,
      'on npmjs.com (Staged Packages, in batches) or with `npm stage approve <stage-id>`.',
      `Approve these ${dependencies.length} first (versions already published were skipped above):`,
      ...dependencies.map((name) => `  ${name}@${version}`),
      `Then approve ${launcher}@${version} last, once all of them are live, so installs always find what it names.`,
    ].join('\n'),
  );
} else {
  console.log(
    options.publish
      ? `Published ${launcher}@${version} and its packages.`
      : 'Dry run: nothing was published. Pass --publish to publish, or --stage to stage.',
  );
}
