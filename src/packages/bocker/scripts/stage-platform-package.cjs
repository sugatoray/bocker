'use strict';

// Copy native/<platform>/ into the checked-in package folder
// src/platform-packages/bocker-<platform>/ so it can be packed and published
// as @bocker/<platform>. The folder's package.json and README.md
// are written by hand and left as they are. Usage:
//   node scripts/stage-platform-package.cjs linux-x64|linux-arm64|darwin-arm64|darwin-x64|win32-x64|win32-arm64
// BOCKER_PACKAGE_ROOT_PATH overrides the package directory (used by tests).

const fs = require('node:fs');
const path = require('node:path');
const { execFileSync } = require('node:child_process');
const { PACKAGES, executable } = require('../bin/platform.cjs');
const { COMPANIONS, checkSize, clean, verify } = require('./platform-packages.cjs');

function fail(message) {
  console.error(message);
  process.exit(1);
}

const key = process.argv[2];
if (!(key in PACKAGES)) {
  const keys = Object.keys(PACKAGES);
  fail(`Unknown platform ${key}. Choose ${keys.slice(0, -1).join(', ')} or ${keys.at(-1)}.`);
}
const { os, cpu } = PACKAGES[key];
const root = process.env.BOCKER_PACKAGE_ROOT_PATH || path.resolve(__dirname, '..');
const main = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
const native = path.join(root, 'native', key);

const { error, out } = verify(root, `bocker-${key}`, main);
if (error) fail(error);

const bocker = executable(key);
const companions = COMPANIONS[os];
const files = [bocker, ...companions];
const build = os === 'linux' ? `scripts/build-linux.sh ${cpu}` : `scripts/build-desktop.sh ${key}`;
for (const file of files) {
  if (!fs.existsSync(path.join(native, file))) {
    fail(`Missing native/${key}/${file}. Run ${build} first.`);
  }
}
// The build writes the licence texts of everything in the binaries here.
if (!fs.existsSync(path.join(native, 'licenses'))) fail(`Missing native/${key}/licenses. Run ${build} first.`);

// A binary for this machine can report its version; a cross build can't run here.
if (key === `${process.platform}-${process.arch}`) {
  const reported = execFileSync(path.join(native, bocker), ['--version'], { encoding: 'utf8' }).trim();
  if (reported !== `bocker ${main.version}`) {
    fail(`native/${key}/${bocker} reports "${reported}", but the package version is ${main.version}.`);
  }
} else {
  console.error(
    `Not running native/${key}/${bocker} on this ${process.platform}-${process.arch} host; check its version on ${key}.`,
  );
}

clean(out);
for (const file of files) {
  fs.copyFileSync(path.join(native, file), path.join(out, file));
  fs.chmodSync(path.join(out, file), file.endsWith('-LICENSE') ? 0o644 : 0o755);
}
// The binaries statically include the libraries THIRD_PARTY.md describes, so
// their notices and licence texts travel with them. Links to files only in
// the main package become absolute.
const source = 'https://github.com/sugatoray/bocker/blob/feat/add_bocker/src/packages/bocker/';
fs.writeFileSync(
  path.join(out, 'THIRD_PARTY.md'),
  fs
    .readFileSync(path.join(root, 'THIRD_PARTY.md'), 'utf8')
    .replaceAll('](scripts/', `](${source}scripts/`)
    .replaceAll('](guest/', `](${source}guest/`),
);
fs.cpSync(path.join(native, 'licenses'), path.join(out, 'licenses'), { recursive: true });
const tooBig = checkSize(root, out);
if (tooBig) fail(tooBig);
console.log(out);
