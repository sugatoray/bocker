'use strict';

// Fill the checked-in BuildKit package folders, which people install on
// request with `npm install --global @bocker/buildkit`:
//   node scripts/stage-buildkit-package.cjs main         -> src/platform-packages/bocker-buildkit/
//   node scripts/stage-buildkit-package.cjs linux-x64    -> src/platform-packages/bocker-buildkit-linux-x64/
//   node scripts/stage-buildkit-package.cjs linux-arm64  -> src/platform-packages/bocker-buildkit-linux-arm64/
// The folders' package.json and README.md are written by hand and left as
// they are. The platform packages get the unmodified upstream buildkitd and
// rootlesskit binaries from native/buildkit-linux-<arch>/ (written by
// scripts/fetch-buildkit.sh), their licences and the licence texts of the Go
// modules in them. buildctl stays out: Docker's
// buildx talks to buildkitd itself. BOCKER_PACKAGE_ROOT_PATH overrides the package
// directory (used by tests).

const fs = require('node:fs');
const path = require('node:path');
const { LINUX } = require('../bin/platform.cjs');
const { BUILDKIT, BUILDKIT_FILES, checkSize, clean, readPins, verify } = require('./platform-packages.cjs');
// licenses/<binary>/ from scripts/licenses.py, one per binary in the package.
const LICENSES = ['buildkitd', 'rootlesskit'];

function fail(message) {
  console.error(message);
  process.exit(1);
}

const key = process.argv[2];
if (key !== 'main' && !(key in LINUX)) {
  fail(`Unknown target ${key}. Choose main, ${Object.keys(LINUX).join(' or ')}.`);
}
const root = process.env.BOCKER_PACKAGE_ROOT_PATH || path.resolve(__dirname, '..');
const main = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
const pins = readPins(path.join(root, 'scripts', 'buildkit.pins'));
const buildkit = `https://github.com/moby/buildkit/tree/${pins.buildkit_version}`;
const rootlesskit = `https://github.com/rootless-containers/rootlesskit/tree/${pins.rootlesskit_version}`;

const notice = `# Third-party software

The \`${BUILDKIT}-linux-*\` packages carry unmodified release binaries from two projects, each under the Apache License 2.0. Their licence texts are \`buildkit-LICENSE\` ([source](https://github.com/moby/buildkit/blob/${pins.buildkit_version}/LICENSE)) and \`rootlesskit-LICENSE\` ([source](https://github.com/rootless-containers/rootlesskit/blob/${pins.rootlesskit_version}/LICENSE)).

They are Go programs, statically linked with Go's standard library (BSD-3-Clause) and the Go modules each build records. Bocker's build collects the licence files of those modules from their sources with \`scripts/licenses.py\`. Each index below lists every module with its source and its packaged licence files:

- [licenses/buildkitd/README.md](licenses/buildkitd/README.md): the modules BuildKit vendors, from \`vendor/\` in BuildKit's source at the same tag, and Go's standard library
- [licenses/rootlesskit/README.md](licenses/rootlesskit/README.md): RootlessKit's modules, from the Go module proxy, checked against the sums the binary records, and Go's standard library

- \`buildkitd\` from [BuildKit ${pins.buildkit_version}](${buildkit}) ([release](https://github.com/moby/buildkit/releases/tag/${pins.buildkit_version}))
- \`rootlesskit\` from [RootlessKit ${pins.rootlesskit_version}](${rootlesskit}) ([release](https://github.com/rootless-containers/rootlesskit/releases/tag/${pins.rootlesskit_version}))

Bocker's build checks each release archive against the SHA-256 digests in \`scripts/buildkit.pins\` before packing it.
`;

const folder = key === 'main' ? 'bocker-buildkit' : `bocker-buildkit-${key}`;
const { error, out } = verify(root, folder, main, pins);
if (error) fail(error);

if (key === 'main') {
  clean(out);
} else {
  const native = path.join(root, 'native', `buildkit-${key}`);
  for (const file of [...BUILDKIT_FILES, ...LICENSES.map((name) => `licenses/${name}`)]) {
    if (!fs.existsSync(path.join(native, file))) {
      fail(`Missing native/buildkit-${key}/${file}. Run scripts/fetch-buildkit.sh ${LINUX[key].cpu} first.`);
    }
  }
  clean(out);
  for (const file of BUILDKIT_FILES) {
    fs.copyFileSync(path.join(native, file), path.join(out, file));
    fs.chmodSync(path.join(out, file), file.endsWith('-LICENSE') ? 0o644 : 0o755);
  }
  for (const name of LICENSES) {
    fs.cpSync(path.join(native, 'licenses', name), path.join(out, 'licenses', name), { recursive: true });
  }
}
fs.writeFileSync(path.join(out, 'THIRD_PARTY.md'), notice);
const tooBig = checkSize(root, out);
if (tooBig) fail(tooBig);
console.log(out);
