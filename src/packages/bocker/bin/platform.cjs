'use strict';

// Which native package serves this machine, and what to say when none does.
// Design: docs/design/desktop-platforms.md in the Bocker experiment.

const fs = require('node:fs');
const path = require('node:path');

// The scope of the platform packages; the main package is @sugatoray-ai/bocker.
const SCOPE = '@bocker';

// Platforms with a published native package, keyed by `${process.platform}-${process.arch}`.
const LINUX = {
  'linux-x64': { os: 'linux', cpu: 'x64', target: 'x86_64-unknown-linux-musl' },
  'linux-arm64': { os: 'linux', cpu: 'arm64', target: 'aarch64-unknown-linux-musl' },
};

// Platforms whose package runs containers in the Bocker VM: vfkit on macOS
// (bundled beside bocker), a WSL2 distribution on Windows.
const DESKTOP = {
  'darwin-arm64': { os: 'darwin', cpu: 'arm64', target: 'aarch64-apple-darwin' },
  'darwin-x64': { os: 'darwin', cpu: 'x64', target: 'x86_64-apple-darwin' },
  'win32-x64': { os: 'win32', cpu: 'x64', target: 'x86_64-pc-windows-gnu' },
  'win32-arm64': { os: 'win32', cpu: 'arm64', target: 'aarch64-pc-windows-gnullvm' },
};

const PACKAGES = { ...LINUX, ...DESKTOP };

// Platforms that will get a package later.
const VM_PLANNED = [];

function packageName(key) {
  return `${SCOPE}/${key}`;
}

function executable(key) {
  return key.startsWith('win32-') ? 'bocker.exe' : 'bocker';
}

// Returns { binary } or { message } for the given platform key.
function locate(key, root) {
  const name = executable(key);
  const checkout = path.join(root, 'native', key, name);
  if (fs.existsSync(checkout)) return { binary: checkout };

  try {
    const manifest = require.resolve(`${packageName(key)}/package.json`, { paths: [root] });
    const binary = path.join(path.dirname(manifest), name);
    if (fs.existsSync(binary)) return { binary };
  } catch {
    // Not installed; explained below.
  }
  return { message: explain(key) };
}

// The directory of the optional BuildKit package for this platform
// (npm install --global @bocker/buildkit), if it is installed.
// Bocker checks its version and binaries itself.
function locateBuildkit(key, root) {
  try {
    return path.dirname(require.resolve(`${SCOPE}/buildkit-${key}/package.json`, { paths: [root] }));
  } catch {
    return undefined;
  }
}

function guestPackageName(key) {
  return `${SCOPE}/guest-${key}`;
}

// The directory of the guest image package for this platform
// (npm install --global @bocker/guest-<platform>), if it is
// installed. Bocker reads it with BOCKER_GUEST_IMAGE_SOURCE_TYPE=npm and
// checks every file itself.
function locateGuest(key, root) {
  if (!(key in DESKTOP)) return undefined;
  try {
    return path.dirname(require.resolve(`${guestPackageName(key)}/package.json`, { paths: [root] }));
  } catch {
    return undefined;
  }
}

function explain(key) {
  const keys = Object.keys(PACKAGES);
  const supported = `${keys.slice(0, -1).join(', ')} and ${keys.at(-1)}`;
  if (key in PACKAGES) {
    const version = require('../package.json').version;
    return (
      `${packageName(key)} is not installed, so there is no Bocker binary for ${key}.\n` +
      "npm skips that optional package with --omit=optional (or --no-optional), or when it can't download it.\n" +
      'Reinstall without that flag: npm install --global @sugatoray-ai/bocker\n' +
      `From release tarballs, install ${packageName(key).slice(1).replace('/', '-')}-${version}.tgz` +
      ' in the same npm install command as the main tarball.'
    );
  }
  if (VM_PLANNED.includes(key)) {
    return `No Bocker package for ${key} yet. Bocker runs on ${supported}.`;
  }
  return `No Bocker build for ${key}. Bocker runs on ${supported}.`;
}

module.exports = {
  SCOPE,
  LINUX,
  DESKTOP,
  PACKAGES,
  VM_PLANNED,
  packageName,
  guestPackageName,
  executable,
  locate,
  locateBuildkit,
  locateGuest,
  explain,
};
