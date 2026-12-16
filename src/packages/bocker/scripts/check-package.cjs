'use strict';

// npm prepack check for the main @sugatoray-ai/bocker package. The native
// binaries ship in per-platform packages (scripts/stage-platform-package.cjs).
// BOCKER_PACKAGE_ROOT overrides the package directory (used by tests).

const { existsSync, readFileSync } = require('node:fs');
const path = require('node:path');

const root = process.env.BOCKER_PACKAGE_ROOT || path.resolve(__dirname, '..');
const manifest = JSON.parse(readFileSync(path.join(root, 'package.json'), 'utf8'));
const { PACKAGES, packageName } = require(path.join(root, 'bin', 'platform.cjs'));

const problems = [];
for (const field of ['os', 'cpu']) {
  if (field in manifest) problems.push(`The main package must install on every platform: remove "${field}".`);
}
const optional = manifest.optionalDependencies || {};
for (const key of Object.keys(PACKAGES)) {
  if (optional[packageName(key)] !== manifest.version) {
    problems.push(`optionalDependencies must pin ${packageName(key)} to ${manifest.version}.`);
  }
}
for (const file of ['bin/bocker.cjs', 'bin/platform.cjs']) {
  if (!existsSync(path.join(root, file))) problems.push(`Missing ${file}.`);
}
if (problems.length) {
  console.error(problems.join('\n'));
  process.exit(1);
}
