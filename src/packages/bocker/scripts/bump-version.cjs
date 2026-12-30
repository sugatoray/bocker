'use strict';

// Move Bocker to a new version in every place it is written: the main
// package.json, Cargo.toml and Cargo.lock, the README's install commands, the
// version named in docs/.scrolls/SPEC.md and docs/docker-cli-parity.md, then
// the platform packages and optionalDependencies through
// sync-platform-packages.cjs. The changelog of each platform package gets an
// entry for the new version: what is under Unreleased, or else a line that says
// nothing changed in that package. The changelogs of Bocker and the repository
// are edited by hand. It checks every place before writing any, so a missing
// one leaves everything as it was.
// Usage:
//   node scripts/bump-version.cjs NEW_VERSION
// BOCKER_PACKAGE_ROOT_PATH overrides the package directory (used by tests).

const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');
const { directory, folders } = require('./platform-packages.cjs');

const args = process.argv.slice(2);
if (args.length !== 1) {
  console.error('usage: node scripts/bump-version.cjs NEW_VERSION');
  process.exit(2);
}
const next = args[0];
if (!/^\d+\.\d+\.\d+$/.test(next)) {
  console.error(`${next} is not a version: use MAJOR.MINOR.PATCH, such as 0.30.0`);
  process.exit(2);
}

const root = process.env.BOCKER_PACKAGE_ROOT_PATH || path.resolve(__dirname, '..');
const repo = path.resolve(root, '..', '..', '..');
const shown = (file) => path.relative(repo, file).split(path.sep).join('/');
const read = (file) => fs.readFileSync(file, 'utf8');
const mainFile = path.join(root, 'package.json');
const current = JSON.parse(read(mainFile)).version;
if (current === next) {
  console.error(`Bocker is already ${current}.`);
  process.exit(1);
}
const old = current.replace(/\./g, '\\.');

// [file, pattern, replacement]; every pattern must match at least once.
const edits = [
  [mainFile, new RegExp(`^(  "version": ")${old}(")`, 'm'), `$1${next}$2`],
  [
    path.join(root, 'Cargo.toml'),
    new RegExp(`^(\\[package\\]\\n(?:(?!\\[)[^\\n]*\\n)*?version = ")${old}(")`, 'm'),
    `$1${next}$2`,
  ],
  [path.join(root, 'Cargo.lock'), new RegExp(`^(name = "bocker"\\nversion = ")${old}(")`, 'm'), `$1${next}$2`],
  [path.join(root, 'README.md'), new RegExp(`-${old}\\.tgz\\b`, 'g'), `-${next}.tgz`],
  [path.join(repo, 'docs', '.scrolls', 'SPEC.md'), new RegExp(`^## Bocker ${old}$`, 'm'), `## Bocker ${next}`],
  [path.join(repo, 'docs', 'docker-cli-parity.md'), new RegExp(`\\bBocker ${old}(?![.\\d])`, 'g'), `Bocker ${next}`],
];

const writes = [];
const missing = [];
for (const [file, pattern, replacement] of edits) {
  const text = fs.existsSync(file) ? read(file) : '';
  if (!pattern.test(text)) {
    missing.push(shown(file));
    continue;
  }
  pattern.lastIndex = 0;
  writes.push([file, text.replace(pattern, replacement)]);
}

// What the changelog of a package says when nothing is under Unreleased.
function unchanged(folder) {
  const none = 'No changes specific to this package.';
  if (folder.startsWith('bocker-buildkit')) return none;
  const program = folder.startsWith('bocker-vm-') ? 'program in the image' : 'program';
  return `${none} The \`bocker\` ${program} is updated to this version.`;
}
const today = new Date().toISOString().slice(0, 10);
for (const folder of folders()) {
  const file = path.join(directory(root), folder, 'CHANGELOG.md');
  const text = fs.existsSync(file) ? read(file).replace(/\r\n/g, '\n') : '';
  const match = /^## \[Unreleased\]\n([\s\S]*?)(?=^## \[)/m.exec(text);
  if (!match) {
    missing.push(shown(file));
    continue;
  }
  const entry = match[1].trim() || unchanged(folder);
  const section = `## [Unreleased]\n\n## [${next}] - ${today}\n\n${entry}\n\n`;
  writes.push([file, text.slice(0, match.index) + section + text.slice(match.index + match[0].length)]);
}
if (missing.length) {
  console.error(
    `Did not find version ${current}, or a place for the new one, in: ${missing.join(', ')}. Nothing was changed.`,
  );
  process.exit(1);
}
const reported = new Set();
const report = (file) => {
  if (!reported.has(file)) console.log(`Updated ${file}`);
  reported.add(file);
};
for (const [file, text] of writes) {
  fs.writeFileSync(file, text);
  report(shown(file));
}

const sync = path.join(__dirname, 'sync-platform-packages.cjs');
const env = { ...process.env, BOCKER_PACKAGE_ROOT_PATH: root };
for (const extra of [[], ['--check']]) {
  const result = spawnSync(process.execPath, [sync, ...extra], { encoding: 'utf8', env });
  for (const line of result.stdout.split('\n')) {
    const match = /^Updated (.+)$/.exec(line);
    if (match) report(shown(path.resolve(repo, match[1])));
  }
  if (result.status !== 0) {
    process.stderr.write(result.stderr);
    process.exit(1);
  }
}
console.log(
  `Bocker ${current} -> ${next}. Add an entry to both Bocker changelogs, check those of the platform packages, run npm run banner:png at the repository root, then run the tests.`,
);
