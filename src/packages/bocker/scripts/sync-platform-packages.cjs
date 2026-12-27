'use strict';

// Copy the fields shared with the main package (version, author, licence and
// links) into every package in src/platform-packages/, the BuildKit versions
// from scripts/buildkit.pins into the BuildKit packages, and the version into
// the main package's optionalDependencies, and the repository's LICENSE into
// the main package and every package folder. Hand-written fields such as name,
// description, os, cpu and files stay as they are. Run npm run keywords:sync
// at the repository root to sync keywords separately. Usage:
//   node scripts/sync-platform-packages.cjs [--check]
// --check writes nothing and fails if a file is out of date.
// BOCKER_PACKAGE_ROOT_PATH overrides the package directory (used by tests).

const fs = require('node:fs');
const path = require('node:path');
const { PACKAGES, packageName } = require('../bin/platform.cjs');
const { apply, directory, expected, folders, json, readPins, same, shown } = require('./platform-packages.cjs');

const args = process.argv.slice(2);
if (args.some((arg) => arg !== '--check')) {
  console.error('usage: node scripts/sync-platform-packages.cjs [--check]');
  process.exit(2);
}
const check = args.includes('--check');
const root = process.env.BOCKER_PACKAGE_ROOT_PATH || path.resolve(__dirname, '..');
const mainFile = path.join(root, 'package.json');
const main = JSON.parse(fs.readFileSync(mainFile, 'utf8'));
const pins = readPins(path.join(root, 'scripts', 'buildkit.pins'));

const updates = [];
const optionalDependencies = { ...main.optionalDependencies };
for (const key of Object.keys(PACKAGES)) optionalDependencies[packageName(key)] = main.version;
updates.push([mainFile, main, apply(main, { optionalDependencies })]);

let missing = false;
for (const folder of folders()) {
  const file = path.join(directory(root), folder, 'package.json');
  if (!fs.existsSync(file)) {
    console.error(`Missing ${shown(root, file)}.`);
    missing = true;
    continue;
  }
  const manifest = JSON.parse(fs.readFileSync(file, 'utf8'));
  updates.push([file, manifest, apply(manifest, expected(folder, main, pins).synced)]);
}

// npm packs a LICENSE file in the package folder whatever "files" says.
const licenseFile = path.resolve(root, '..', '..', '..', 'LICENSE');
if (!fs.existsSync(licenseFile)) {
  console.error(`Missing ${shown(root, licenseFile)}.`);
  process.exit(1);
}
const license = fs.readFileSync(licenseFile);
const licenseCopies = [path.join(root, 'LICENSE')];
for (const folder of folders()) {
  if (fs.existsSync(path.join(directory(root), folder)))
    licenseCopies.push(path.join(directory(root), folder, 'LICENSE'));
}

let stale = false;
for (const file of licenseCopies) {
  if (fs.existsSync(file) && fs.readFileSync(file).equals(license)) continue;
  if (check) {
    console.error(`${shown(root, file)} is out of date.`);
    stale = true;
  } else {
    fs.writeFileSync(file, license);
    console.log(`Updated ${shown(root, file)}`);
  }
}
for (const [file, before, after] of updates) {
  if (same(before, after)) continue;
  if (check) {
    console.error(`${shown(root, file)} is out of date.`);
    stale = true;
  } else {
    fs.writeFileSync(file, json(after));
    console.log(`Updated ${shown(root, file)}`);
  }
}
if (missing) process.exit(1);
if (stale) {
  console.error('Run node scripts/sync-platform-packages.cjs.');
  process.exit(1);
}
