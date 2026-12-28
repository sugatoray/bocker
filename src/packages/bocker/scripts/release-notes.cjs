'use strict';

// Print the npm part of a GitHub release's notes, in Markdown: how to install
// Bocker, and a link to each npm package at this version. The version is the
// one in package.json. The "Bocker VM image release" workflow adds the text to
// the draft release. The links work once that version is on npm.
// Usage:
//   node scripts/release-notes.cjs
// BOCKER_PACKAGE_ROOT_PATH overrides the package directory (used by tests).

const fs = require('node:fs');
const path = require('node:path');
const { DESKTOP, LINUX, SCOPE, packageName, vmPackageName } = require('../bin/platform.cjs');

if (process.argv.length > 2) {
  console.error('usage: node scripts/release-notes.cjs');
  process.exit(2);
}

const root = process.env.BOCKER_PACKAGE_ROOT_PATH || path.resolve(__dirname, '..');
const { name: launcher, version } = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
const desktop = (os) => Object.keys(DESKTOP).filter((key) => DESKTOP[key].os === os);

const sections = [
  ['Main package', [launcher]],
  ['Linux', Object.keys(LINUX).map(packageName)],
  ['macOS', desktop('darwin').map(packageName)],
  ['Windows', desktop('win32').map(packageName)],
  ['VM images for macOS and Windows (optional)', Object.keys(DESKTOP).map(vmPackageName)],
  [
    'BuildKit (optional)',
    [`${SCOPE}/buildkit`, ...Object.keys(LINUX).map((key) => `${SCOPE}/buildkit-${key}`)],
  ],
];

const lines = [
  '## npm packages',
  '',
  `Install Bocker with \`npm install --global ${launcher}@${version}\`. npm picks the right package for your platform.`,
];
for (const [title, names] of sections) {
  lines.push('', `**${title}**`, '');
  for (const name of names) lines.push(`- [${name}](https://www.npmjs.com/package/${name}/v/${version})`);
}
console.log(lines.join('\n'));
