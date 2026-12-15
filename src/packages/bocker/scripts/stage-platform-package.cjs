'use strict';

// Write npm/<platform>/ from native/<platform>/ so it can be packed and
// published as @sugatoray-ai/bocker-<platform>. Usage:
//   node scripts/stage-platform-package.cjs linux-x64|linux-arm64
// BOCKER_PACKAGE_ROOT overrides the package directory (used by tests).

const fs = require('node:fs');
const path = require('node:path');
const { execFileSync } = require('node:child_process');
const { LINUX, packageName } = require('../bin/platform.cjs');

function fail(message) {
  console.error(message);
  process.exit(1);
}

const key = process.argv[2];
if (!(key in LINUX)) {
  fail(`Unknown platform ${key}. Choose ${Object.keys(LINUX).join(' or ')}.`);
}
const { os, cpu } = LINUX[key];
const root = process.env.BOCKER_PACKAGE_ROOT || path.resolve(__dirname, '..');
const main = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
const native = path.join(root, 'native', key);

const files = ['bocker', 'youki', 'youki-LICENSE'];
for (const file of files) {
  if (!fs.existsSync(path.join(native, file))) {
    fail(`Missing native/${key}/${file}. Run scripts/build-linux.sh ${cpu} first.`);
  }
}

// A binary for this machine can report its version; a cross build can't run here.
if (key === `${process.platform}-${process.arch}`) {
  const reported = execFileSync(path.join(native, 'bocker'), ['--version'], { encoding: 'utf8' }).trim();
  if (reported !== `bocker ${main.version}`) {
    fail(`native/${key}/bocker reports "${reported}", but the package version is ${main.version}.`);
  }
} else {
  console.error(`Not running native/${key}/bocker on this ${process.platform}-${process.arch} host; check its version on ${key}.`);
}

const out = path.join(root, 'npm', key);
fs.rmSync(out, { recursive: true, force: true });
fs.mkdirSync(out, { recursive: true });
for (const file of files) {
  fs.copyFileSync(path.join(native, file), path.join(out, file));
  fs.chmodSync(path.join(out, file), file === 'youki-LICENSE' ? 0o644 : 0o755);
}
// The binaries statically include the libraries THIRD_PARTY.md describes, so
// their notices travel with them. Links to files only in the main package
// become absolute.
const source = 'https://github.com/sugatoray/devx/blob/codex/add_bocker/src/experiments/expt_create_bocker/src/packages/bocker/';
fs.writeFileSync(path.join(out, 'THIRD_PARTY.md'),
  fs.readFileSync(path.join(root, 'THIRD_PARTY.md'), 'utf8').replaceAll('](scripts/', `](${source}scripts/`).replaceAll('](guest/', `](${source}guest/`));
fs.cpSync(path.join(root, 'licenses'), path.join(out, 'licenses'), { recursive: true });
files.push('THIRD_PARTY.md', 'licenses');

fs.writeFileSync(path.join(out, 'package.json'), `${JSON.stringify({
  name: packageName(key),
  version: main.version,
  description: `The ${key} binaries for ${main.name}. Install ${main.name} instead.`,
  os: [os],
  cpu: [cpu],
  files,
  license: main.license,
}, null, 2)}\n`);
fs.writeFileSync(path.join(out, 'README.md'), `# ${packageName(key)}

The native \`bocker\` and \`youki\` binaries for ${key}. Install [\`${main.name}\`](https://www.npmjs.com/package/${main.name}) instead: npm adds this package to it automatically on ${key}.
`);
console.log(out);
