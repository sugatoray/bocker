'use strict';

// The npm packages kept in src/platform-packages/: the six
// @bocker/<platform> packages, the three BuildKit packages and
// the four @bocker/vm-<platform> VM image packages.
// Each folder's package.json, README.md and CHANGELOG.md are written by hand. Staging adds
// the binaries and notices, which git ignores, and
// scripts/sync-platform-packages.cjs keeps the fields shared with the main
// package in step.

const fs = require('node:fs');
const path = require('node:path');
const { DESKTOP, LINUX, PACKAGES, SCOPE, executable } = require('../bin/platform.cjs');

// Copied from the main package; a field the main package lacks is removed.
const SHARED = ['version', 'author', 'contributors', 'license', 'homepage', 'repository', 'bugs', 'funding'];
const BUILDKIT = `${SCOPE}/buildkit`;
const BUILDKIT_LICENSE = 'Apache-2.0';
// The VM image holds Alpine packages under the GPL and other licences.
const VM_LICENSE = 'SEE LICENSE IN THIRD_PARTY.md';
// Linux packages carry the youki runtime; macOS packages carry vfkit, which
// runs the Bocker VM; the Windows package reaches the VM through WSL2.
const COMPANIONS = { linux: ['youki', 'youki-LICENSE'], darwin: ['vfkit', 'vfkit-LICENSE'], win32: [] };
const BUILDKIT_FILES = ['buildkitd', 'rootlesskit', 'buildkit-LICENSE', 'rootlesskit-LICENSE'];
// Copies of the repository's files, which scripts/sync-platform-packages.cjs
// keeps in step. npm always packs LICENSE, but SECURITY.md and CHANGELOG.md
// only from "files".
const COPIES = ['LICENSE', 'SECURITY.md'];
// Everything else in a package folder comes from staging.
const KEEP = ['.gitignore', 'package.json', 'README.md', 'CHANGELOG.md', ...COPIES];
// The npm registry documents no size limit, but uploads of 200 to 256 MB fail
// with HTTP 413 and npm's maintainers advise staying well under that
// (npm/npm#12750). The largest package, a VM image, is about 120 MB.
const MAX_PACKAGE_BYTES = 150_000_000;
const SYNC = 'Run node scripts/sync-platform-packages.cjs.';

function readPins(file) {
  const pins = {};
  for (const line of fs.readFileSync(file, 'utf8').split(/\r?\n/)) {
    const match = /^([a-z0-9_]+)=(\S+)$/.exec(line);
    if (match) pins[match[1]] = match[2];
  }
  return pins;
}

// src/platform-packages, beside src/packages/bocker.
function directory(root) {
  return path.resolve(root, '..', '..', 'platform-packages');
}

// A path as it appears in the repository, for messages.
function shown(root, file) {
  return path
    .relative(path.resolve(root, '..', '..', '..'), file)
    .split(path.sep)
    .join('/');
}

function folders() {
  return [
    ...Object.keys(PACKAGES).map((key) => `bocker-${key}`),
    'bocker-buildkit',
    ...Object.keys(LINUX).map((key) => `bocker-buildkit-${key}`),
    ...Object.keys(DESKTOP).map((key) => `bocker-vm-${key}`),
  ];
}

// The VM image files a desktop platform's driver boots from: the kernel
// and initramfs for vfkit on macOS, the root filesystem for WSL2 on Windows.
function vmPayload(key) {
  const { os, cpu } = DESKTOP[key];
  return os === 'darwin' ? [cpu === 'x64' ? 'vmlinuz' : 'Image', 'initramfs.gz'] : ['rootfs.tar.gz'];
}

// What a folder's manifest must say: "synced" fields come from the main
// package and the BuildKit pins, "fixed" ones from the folder's platform.
function expected(folder, main, pins) {
  const synced = {};
  for (const field of SHARED) synced[field] = main[field];
  // npm links each package to its own folder in the repository.
  if (main.repository && typeof main.repository === 'object') {
    synced.repository = { ...main.repository, directory: `src/platform-packages/${folder}` };
  }
  // npm publishes scoped packages as private unless told otherwise.
  synced.publishConfig = { access: 'public' };
  if (folder === 'bocker-buildkit') {
    const optionalDependencies = {};
    for (const key of Object.keys(LINUX)) optionalDependencies[`${BUILDKIT}-${key}`] = main.version;
    return {
      synced: { ...synced, license: BUILDKIT_LICENSE, optionalDependencies },
      fixed: { name: BUILDKIT, os: ['linux'], files: ['README.md', 'CHANGELOG.md', 'SECURITY.md', 'THIRD_PARTY.md'] },
    };
  }
  if (folder.startsWith('bocker-buildkit-')) {
    const key = folder.slice('bocker-buildkit-'.length);
    const { os, cpu } = LINUX[key];
    return {
      synced: {
        ...synced,
        license: BUILDKIT_LICENSE,
        bocker: { buildkit: pins.buildkit_version, rootlesskit: pins.rootlesskit_version },
      },
      fixed: {
        name: `${BUILDKIT}-${key}`,
        os: [os],
        cpu: [cpu],
        files: ['README.md', 'CHANGELOG.md', 'SECURITY.md', 'THIRD_PARTY.md', ...BUILDKIT_FILES, 'licenses'],
      },
    };
  }
  if (folder.startsWith('bocker-vm-')) {
    const key = folder.slice('bocker-vm-'.length);
    const { os, cpu } = DESKTOP[key];
    return {
      synced: { ...synced, license: VM_LICENSE },
      fixed: {
        name: `${SCOPE}/vm-${key}`,
        os: [os],
        cpu: [cpu],
        files: ['manifest.json', ...vmPayload(key), 'CHANGELOG.md', 'SECURITY.md', 'THIRD_PARTY.md', 'licenses'],
      },
    };
  }
  const key = folder.slice('bocker-'.length);
  const { os, cpu } = PACKAGES[key];
  return {
    synced,
    fixed: {
      name: `${SCOPE}/${key}`,
      os: [os],
      cpu: [cpu],
      files: [executable(key), ...COMPANIONS[os], 'CHANGELOG.md', 'SECURITY.md', 'THIRD_PARTY.md', 'licenses'],
    },
  };
}

function same(a, b) {
  return JSON.stringify(a) === JSON.stringify(b);
}

// The manifest with the synced fields set, keeping every other field and the
// order of the existing ones.
function apply(manifest, synced) {
  const result = { ...manifest };
  for (const [field, value] of Object.entries(synced)) {
    if (value === undefined) delete result[field];
    else result[field] = value;
  }
  return result;
}

function json(value) {
  return `${JSON.stringify(value, null, 2)}\n`;
}

function list(items) {
  return items.length > 1 ? `${items.slice(0, -1).join(', ')} and ${items.at(-1)}` : items.join('');
}

// The checked-in manifest for a folder, or the reason it can't be published.
function verify(root, folder, main, pins) {
  const file = path.join(directory(root), folder, 'package.json');
  if (!fs.existsSync(file)) return { error: `Missing ${shown(root, file)}.` };
  const manifest = JSON.parse(fs.readFileSync(file, 'utf8'));
  const { synced, fixed } = expected(folder, main, pins);
  const problem = (message) => ({ error: `${shown(root, file)}: ${message}` });
  for (const field of ['name', 'os', 'cpu']) {
    if (field in fixed && !same(manifest[field], fixed[field])) {
      return problem(`"${field}" must be ${JSON.stringify(fixed[field])}.`);
    }
  }
  if (!Array.isArray(manifest.files) || !same([...manifest.files].sort(), [...fixed.files].sort())) {
    return problem(`"files" must list ${list(fixed.files)}.`);
  }
  if (manifest.bin !== undefined) return problem('"bin" belongs only in the main package.');
  for (const [field, value] of Object.entries(synced)) {
    if (!same(manifest[field], value)) {
      return problem(
        value === undefined
          ? `"${field}" must not be set, as the main package has none. ${SYNC}`
          : `"${field}" must be ${JSON.stringify(value)}. ${SYNC}`,
      );
    }
  }
  const changelog = path.join(path.dirname(file), 'CHANGELOG.md');
  const text = fs.existsSync(changelog) ? fs.readFileSync(changelog, 'utf8') : '';
  if (!text.split(/\r?\n/).some((line) => line.startsWith(`## [${main.version}] - `))) {
    return { error: `${shown(root, changelog)} has no entry for ${main.version}.` };
  }
  return { manifest, out: path.dirname(file) };
}

// Empty a package folder of earlier staging output.
function clean(out) {
  for (const entry of fs.readdirSync(out)) {
    if (!KEEP.includes(entry)) fs.rmSync(path.join(out, entry), { recursive: true, force: true });
  }
}

// Why a staged package folder is too big to publish, or null.
function checkSize(root, out) {
  const limit = Number(process.env.BOCKER_PACKAGE_SIZE_LIMIT) || MAX_PACKAGE_BYTES;
  let total = 0;
  for (const name of fs.readdirSync(out, { recursive: true })) {
    const stat = fs.statSync(path.join(out, name));
    if (stat.isFile()) total += stat.size;
  }
  return total > limit
    ? `${shown(root, out)} holds ${total} bytes, over the ${limit}-byte limit for an npm package.`
    : null;
}

module.exports = {
  BUILDKIT,
  BUILDKIT_FILES,
  COMPANIONS,
  COPIES,
  VM_LICENSE,
  MAX_PACKAGE_BYTES,
  apply,
  checkSize,
  clean,
  directory,
  expected,
  folders,
  vmPayload,
  json,
  readPins,
  same,
  shown,
  verify,
};
