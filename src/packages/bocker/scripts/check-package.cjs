'use strict';

// npm prepack check for the main @sugatoray-ai/bocker package. The native
// binaries ship in per-platform packages (scripts/stage-platform-package.cjs).
// BOCKER_PACKAGE_ROOT_PATH overrides the package directory (used by tests).

const { existsSync, readFileSync } = require('node:fs');
const path = require('node:path');

const root = process.env.BOCKER_PACKAGE_ROOT_PATH || path.resolve(__dirname, '..');
const manifest = JSON.parse(readFileSync(path.join(root, 'package.json'), 'utf8'));
const { PACKAGES, SCOPE, packageName } = require(path.join(root, 'bin', 'platform.cjs'));

const problems = [];
for (const field of ['os', 'cpu']) {
  if (field in manifest) problems.push(`The main package must install on every platform: remove "${field}".`);
}
// npm publishes a scoped package as private unless told otherwise.
if (manifest.publishConfig?.access !== 'public') {
  problems.push('The main package must be public: set "publishConfig": { "access": "public" }.');
}
const optional = manifest.optionalDependencies || {};
for (const key of Object.keys(PACKAGES)) {
  if (optional[packageName(key)] !== manifest.version) {
    problems.push(`optionalDependencies must pin ${packageName(key)} to ${manifest.version}.`);
  }
}
// The VM image packages are about 100 MB each, so a plain install leaves them out.
for (const field of ['dependencies', 'optionalDependencies', 'peerDependencies']) {
  for (const name of Object.keys(manifest[field] || {})) {
    if (name.startsWith(`${SCOPE}/vm-`)) {
      problems.push(`${name} must not be a dependency: users install the VM image package on request.`);
    }
  }
}
for (const file of ['LICENSE', 'SECURITY.md', 'bin/bocker.cjs', 'bin/platform.cjs']) {
  if (!existsSync(path.join(root, file))) problems.push(`Missing ${file}.`);
}
if (problems.length) {
  console.error(problems.join('\n'));
  process.exit(1);
}
