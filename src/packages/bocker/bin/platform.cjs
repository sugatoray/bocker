'use strict';

// Which native package serves this machine, and what to say when none does.
// Design: docs/design/desktop-platforms.md in the Bocker experiment.

const fs = require('node:fs');
const path = require('node:path');

const SCOPE = '@sugatoray-ai';

// Platforms with a published native package, keyed by `${process.platform}-${process.arch}`.
const LINUX = {
  'linux-x64': { os: 'linux', cpu: 'x64', target: 'x86_64-unknown-linux-musl' },
  'linux-arm64': { os: 'linux', cpu: 'arm64', target: 'aarch64-unknown-linux-musl' },
};

// Platforms that will run Bocker in a managed Linux VM (phases 2 to 5).
const VM_PLANNED = ['darwin-arm64', 'darwin-x64', 'win32-x64', 'win32-arm64'];

function packageName(key) {
  return `${SCOPE}/bocker-${key}`;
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
// (npm install --global @sugatoray-ai/bocker-buildkit), if it is installed.
// Bocker checks its version and binaries itself.
function locateBuildkit(key, root) {
  try {
    return path.dirname(require.resolve(`${SCOPE}/bocker-buildkit-${key}/package.json`, { paths: [root] }));
  } catch {
    return undefined;
  }
}

function explain(key) {
  const supported = Object.keys(LINUX).join(' and ');
  if (key in LINUX) {
    const version = require('../package.json').version;
    return `${packageName(key)} is not installed, so there is no Bocker binary for ${key}.\n`
      + "npm skips that optional package with --omit=optional (or --no-optional), or when it can't download it.\n"
      + 'Reinstall without that flag: npm install --global @sugatoray-ai/bocker\n'
      + `From release tarballs, install ${packageName(key).slice(1).replace('/', '-')}-${version}.tgz`
      + ' in the same npm install command as the main tarball.';
  }
  if (VM_PLANNED.includes(key)) {
    const windows = key.startsWith('win32-');
    const system = windows ? 'Windows' : 'macOS';
    const workaround = windows
      ? 'Until then, install Bocker inside a WSL2 Linux distribution and run it there.'
      : 'Until then, run Bocker inside a Linux VM such as Lima, UTM or OrbStack.';
    return `On ${system}, Linux containers run in a Linux virtual machine, as they do with Docker Desktop.\n`
      + `Bocker's managed Linux VM for ${system} is not available yet. ${workaround}\n`
      + `Bocker runs natively on ${supported}.`;
  }
  return `No Bocker build for ${key}. Bocker runs on ${supported}.`;
}

module.exports = { SCOPE, LINUX, VM_PLANNED, packageName, executable, locate, locateBuildkit, explain };
