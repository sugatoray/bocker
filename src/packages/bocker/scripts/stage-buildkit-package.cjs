'use strict';

// Fill the checked-in BuildKit package folders, which people install on
// request with `npm install --global @sugatoray-ai/bocker-buildkit`:
//   node scripts/stage-buildkit-package.cjs main         -> src/platform-packages/bocker-buildkit/
//   node scripts/stage-buildkit-package.cjs linux-x64    -> src/platform-packages/bocker-buildkit-linux-x64/
//   node scripts/stage-buildkit-package.cjs linux-arm64  -> src/platform-packages/bocker-buildkit-linux-arm64/
// The folders' package.json and README.md are written by hand and left as
// they are. The platform packages get the unmodified upstream buildkitd and
// rootlesskit binaries from native/buildkit-linux-<arch>/ (written by
// scripts/fetch-buildkit.sh) and their licences. buildctl stays out: Docker's
// buildx talks to buildkitd itself. BOCKER_PACKAGE_ROOT overrides the package
// directory (used by tests).

const fs = require('node:fs');
const path = require('node:path');
const { LINUX } = require('../bin/platform.cjs');
const { BUILDKIT, BUILDKIT_FILES, clean, readPins, verify } = require('./platform-packages.cjs');

function fail(message) {
  console.error(message);
  process.exit(1);
}

const key = process.argv[2];
if (key !== 'main' && !(key in LINUX)) {
  fail(`Unknown target ${key}. Choose main, ${Object.keys(LINUX).join(' or ')}.`);
}
const root = process.env.BOCKER_PACKAGE_ROOT || path.resolve(__dirname, '..');
const main = JSON.parse(fs.readFileSync(path.join(root, 'package.json'), 'utf8'));
const pins = readPins(path.join(root, 'scripts', 'buildkit.pins'));
const buildkit = `https://github.com/moby/buildkit/tree/${pins.buildkit_version}`;
const rootlesskit = `https://github.com/rootless-containers/rootlesskit/tree/${pins.rootlesskit_version}`;

const notice = `# Third-party software

The \`${BUILDKIT}-linux-*\` packages carry unmodified release binaries from two projects, each under the Apache License 2.0. Their licence texts are in \`buildkit-LICENSE\` and \`rootlesskit-LICENSE\`. They are Go programs, statically linked with Go's standard library (BSD-3-Clause) and the Go modules each project lists in its \`go.mod\`; those modules' licences are in each project's \`vendor/\` directory at the same tag.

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
  for (const file of BUILDKIT_FILES) {
    if (!fs.existsSync(path.join(native, file))) {
      fail(`Missing native/buildkit-${key}/${file}. Run scripts/fetch-buildkit.sh ${LINUX[key].cpu} first.`);
    }
  }
  clean(out);
  for (const file of BUILDKIT_FILES) {
    fs.copyFileSync(path.join(native, file), path.join(out, file));
    fs.chmodSync(path.join(out, file), file.endsWith('-LICENSE') ? 0o644 : 0o755);
  }
}
fs.writeFileSync(path.join(out, 'THIRD_PARTY.md'), notice);
console.log(out);
