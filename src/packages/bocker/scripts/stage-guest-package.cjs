'use strict';

// Stage @bocker/guest-<platform> in src/platform-packages/ from
// scripts/build-guest.sh's output: the guest image's manifest.json and the
// files the platform's driver boots from (the kernel and initramfs.gz for
// vfkit on macOS, rootfs.tar.gz for WSL2 on Windows), with the image's
// licence notes and licence texts: licenses/ holds those build-guest.sh
// collected for the binaries it adds and licenses/alpine/, which
// `scripts/licenses.py alpine` writes from the source bundle. Usage:
//   node scripts/stage-guest-package.cjs darwin-arm64|darwin-x64|win32-x64|win32-arm64
// BOCKER_GUEST_IMAGE_OUT_PATH names build-guest.sh's output directory (default dist/guest).
// BOCKER_GUEST_IMAGE_SHA256_X64 or _ARM64, when set, must be the manifest's SHA-256,
// so the package holds the image the macOS and Windows clients pin.
// BOCKER_PACKAGE_ROOT_PATH overrides the package directory (used by tests).

const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const { DESKTOP } = require('../bin/platform.cjs');
const { checkSize, clean, guestPayload, verify } = require('./platform-packages.cjs');
// licenses/<binary>/ from build-guest.sh, for the binaries it adds to Alpine.
const LICENSES = ['bocker', 'youki', 'buildkitd', 'buildctl', 'rootlesskit'];

function fail(message) {
  console.error(message);
  process.exit(1);
}

function sha256(bytes) {
  return crypto.createHash('sha256').update(bytes).digest('hex');
}

const key = process.argv[2];
if (!(key in DESKTOP)) {
  const keys = Object.keys(DESKTOP);
  fail(`Unknown platform ${key}. Choose ${keys.slice(0, -1).join(', ')} or ${keys.at(-1)}.`);
}
const root = process.env.BOCKER_PACKAGE_ROOT_PATH || path.resolve(__dirname, '..');
const main = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
const { error, out } = verify(root, `bocker-guest-${key}`, main);
if (error) fail(error);

const { cpu } = DESKTOP[key];
const dist = process.env.BOCKER_GUEST_IMAGE_OUT_PATH
  ? path.resolve(process.env.BOCKER_GUEST_IMAGE_OUT_PATH)
  : path.join(root, 'dist', 'guest');
const guest = path.join(dist, `linux-${cpu}`);
const shown = (file) => path.relative(root, path.join(guest, file)).split(path.sep).join('/');
const build = `Run scripts/build-guest.sh ${cpu} first.`;

if (!fs.existsSync(path.join(guest, 'manifest.json'))) fail(`Missing ${shown('manifest.json')}. ${build}`);
const bytes = fs.readFileSync(path.join(guest, 'manifest.json'));
const digest = sha256(bytes);
const pinName = `BOCKER_GUEST_IMAGE_SHA256_${cpu.toUpperCase()}`;
const pin = process.env[pinName];
if (pin && pin.toLowerCase() !== digest) {
  fail(`${shown('manifest.json')} has SHA-256 ${digest}, but ${pinName} is ${pin}.`);
}
const manifest = JSON.parse(bytes);
const platform = cpu === 'x64' ? 'linux/amd64' : 'linux/arm64';
if (manifest.bocker !== main.version)
  fail(`${shown('manifest.json')} is for Bocker ${manifest.bocker}, not ${main.version}.`);
if (manifest.platform !== platform) fail(`${shown('manifest.json')} is for ${manifest.platform}, not ${platform}.`);

const payload = guestPayload(key);
for (const file of payload) {
  const source = path.join(guest, file);
  if (!fs.existsSync(source)) fail(`Missing ${shown(file)}. ${build}`);
  const entry = manifest.files?.[file];
  if (!entry || fs.statSync(source).size !== entry.size || sha256(fs.readFileSync(source)) !== entry.sha256) {
    fail(`${shown(file)} does not match its manifest.json.`);
  }
}

for (const name of LICENSES) {
  if (!fs.existsSync(path.join(guest, 'licenses', name))) fail(`Missing ${shown(`licenses/${name}`)}. ${build}`);
}
if (!fs.existsSync(path.join(guest, 'licenses', 'alpine'))) {
  fail(
    `Missing ${shown('licenses/alpine')}. Run scripts/licenses.py alpine bocker-guest-sources.tar ${shown('licenses/alpine')} --arch ${cpu} once scripts/guest-release.py has bundled the sources.`,
  );
}

clean(out);
for (const file of ['manifest.json', ...payload]) {
  fs.copyFileSync(path.join(guest, file), path.join(out, file));
  fs.chmodSync(path.join(out, file), 0o644);
}
fs.cpSync(path.join(guest, 'licenses'), path.join(out, 'licenses'), { recursive: true });

// The guest image section of THIRD_PARTY.md, with links to files only in the
// main package made absolute, and where this image's sources are.
const notes = fs.readFileSync(path.join(root, 'THIRD_PARTY.md'), 'utf8').replace(/\r\n/g, '\n');
const start = notes.indexOf('## Guest image\n');
if (start < 0) fail('THIRD_PARTY.md has no "## Guest image" section.');
const end = notes.indexOf('\n## ', start + 1);
const section = notes.slice(start + '## Guest image\n'.length, end < 0 ? undefined : end).trim();
const source = 'https://github.com/sugatoray/bocker/blob/feat/add_bocker/src/packages/bocker/';
const release = `https://github.com/sugatoray/bocker/releases/download/bocker-v${main.version}/`;
fs.writeFileSync(
  path.join(out, 'THIRD_PARTY.md'),
  `# Bocker guest image notices

${section.replaceAll('](guest/', `](${source}guest/`)}

## Sources

The corresponding sources of the image in this package are in [bocker-guest-sources.tar](${release}bocker-guest-sources.tar), listed with their licences in [bocker-guest-sources.json](${release}bocker-guest-sources.json). If you can't download them from there, anyone may ask for the same sources for at least three years after this package's release, on a physical medium or by another download, for no more than the cost of providing them, by opening an issue at https://github.com/sugatoray/bocker/issues.
`,
);
const tooBig = checkSize(root, out);
if (tooBig) fail(tooBig);
console.log(out);
