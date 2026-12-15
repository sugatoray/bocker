'use strict';

// Write the optional BuildKit npm packages, which people install on request
// with `npm install --global @sugatoray-ai/bocker-buildkit`:
//   node scripts/stage-buildkit-package.cjs main         -> npm/buildkit/
//   node scripts/stage-buildkit-package.cjs linux-x64    -> npm/buildkit-linux-x64/
//   node scripts/stage-buildkit-package.cjs linux-arm64  -> npm/buildkit-linux-arm64/
// The platform packages carry the unmodified upstream buildkitd and
// rootlesskit binaries from native/buildkit-linux-<arch>/ (written by
// scripts/fetch-buildkit.sh) and their licences. buildctl stays out: Docker's
// buildx talks to buildkitd itself. BOCKER_PACKAGE_ROOT overrides the package
// directory (used by tests).

const fs = require('node:fs');
const path = require('node:path');
const { LINUX, SCOPE } = require('../bin/platform.cjs');

const NAME = `${SCOPE}/bocker-buildkit`;
const LICENSE = 'Apache-2.0';

function fail(message) {
  console.error(message);
  process.exit(1);
}

function readPins(file) {
  const pins = {};
  for (const line of fs.readFileSync(file, 'utf8').split('\n')) {
    const match = /^([a-z0-9_]+)=(\S+)$/.exec(line);
    if (match) pins[match[1]] = match[2];
  }
  return pins;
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

The \`${NAME}-linux-*\` packages carry unmodified release binaries from two projects, each under the Apache License 2.0. Their licence texts are in \`buildkit-LICENSE\` and \`rootlesskit-LICENSE\`. They are Go programs, statically linked with Go's standard library (BSD-3-Clause) and the Go modules each project lists in its \`go.mod\`; those modules' licences are in each project's \`vendor/\` directory at the same tag.

- \`buildkitd\` from [BuildKit ${pins.buildkit_version}](${buildkit}) ([release](https://github.com/moby/buildkit/releases/tag/${pins.buildkit_version}))
- \`rootlesskit\` from [RootlessKit ${pins.rootlesskit_version}](${rootlesskit}) ([release](https://github.com/rootless-containers/rootlesskit/releases/tag/${pins.rootlesskit_version}))

Bocker's build checks each release archive against the SHA-256 digests in \`scripts/buildkit.pins\` before packing it.
`;

function write(out, manifest, readme, files) {
  fs.writeFileSync(path.join(out, 'package.json'), `${JSON.stringify({ ...manifest, files, license: LICENSE }, null, 2)}\n`);
  fs.writeFileSync(path.join(out, 'README.md'), readme);
  fs.writeFileSync(path.join(out, 'THIRD_PARTY.md'), notice);
  console.log(out);
}

const install = `npm install --global ${NAME}`;
const versions = `BuildKit ${pins.buildkit_version} and RootlessKit ${pins.rootlesskit_version}`;

if (key === 'main') {
  const out = path.join(root, 'npm', 'buildkit');
  fs.rmSync(out, { recursive: true, force: true });
  fs.mkdirSync(out, { recursive: true });
  const optionalDependencies = {};
  for (const platform of Object.keys(LINUX)) optionalDependencies[`${NAME}-${platform}`] = main.version;
  write(out, {
    name: NAME,
    version: main.version,
    description: `Rootless BuildKit for ${main.name}, so docker build works without DOCKER_BUILDKIT=0.`,
    os: ['linux'],
    optionalDependencies,
  }, `# ${NAME}

${versions} for [\`${main.name}\`](https://www.npmjs.com/package/${main.name}) on Linux, so \`docker build\` and \`docker compose build\` use BuildKit against Bocker. Install it next to Bocker when you build images:

\`\`\`sh
${install}
\`\`\`

npm adds the package for your machine (\`${NAME}-linux-x64\` or \`-linux-arm64\`). It comes from the npm registry, so it installs where \`github.com\` is blocked. BuildKit needs cgroup v2 and subordinate user IDs.
`, ['README.md', 'THIRD_PARTY.md']);
} else {
  const { os, cpu } = LINUX[key];
  const native = path.join(root, 'native', `buildkit-${key}`);
  const binaries = ['buildkitd', 'rootlesskit'];
  const licences = ['buildkit-LICENSE', 'rootlesskit-LICENSE'];
  for (const file of [...binaries, ...licences]) {
    if (!fs.existsSync(path.join(native, file))) {
      fail(`Missing native/buildkit-${key}/${file}. Run scripts/fetch-buildkit.sh ${cpu} first.`);
    }
  }
  const out = path.join(root, 'npm', `buildkit-${key}`);
  fs.rmSync(out, { recursive: true, force: true });
  fs.mkdirSync(out, { recursive: true });
  for (const file of [...binaries, ...licences]) {
    fs.copyFileSync(path.join(native, file), path.join(out, file));
    fs.chmodSync(path.join(out, file), binaries.includes(file) ? 0o755 : 0o644);
  }
  write(out, {
    name: `${NAME}-${key}`,
    version: main.version,
    description: `The ${key} BuildKit binaries for ${NAME}. Install ${NAME} instead.`,
    os: [os],
    cpu: [cpu],
    bocker: { buildkit: pins.buildkit_version, rootlesskit: pins.rootlesskit_version },
  }, `# ${NAME}-${key}

The unmodified \`buildkitd\` (${pins.buildkit_version}) and \`rootlesskit\` (${pins.rootlesskit_version}) binaries for ${key}. Install \`${NAME}\` instead, and npm adds this package on ${key}:

\`\`\`sh
${install}
\`\`\`
`, ['README.md', 'THIRD_PARTY.md', ...binaries, ...licences]);
}
