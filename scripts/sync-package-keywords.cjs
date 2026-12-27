'use strict';

const fs = require('node:fs');
const yaml = require('yaml');
const { folders, json, same } = require('../src/packages/bocker/scripts/platform-packages.cjs');

function validateList(name, terms) {
  if (!Array.isArray(terms) || terms.some((term) => typeof term !== 'string' || !term || term !== term.trim())) {
    throw new Error(`Expected a list of non-empty, trimmed keywords for ${name}.`);
  }
}

function planUpdates() {
  const { shared, packages } = yaml.parse(fs.readFileSync('meta/package-keywords.yml', 'utf8'));
  validateList('shared', shared);
  const remaining = new Map(Object.entries(packages));
  const files = [
    'src/packages/bocker/package.json',
    ...folders().map((folder) => `src/platform-packages/${folder}/package.json`),
  ];
  const updates = [];
  for (const file of files) {
    const manifest = JSON.parse(fs.readFileSync(file, 'utf8'));
    const { name, keywords } = manifest;
    const extra = remaining.get(name);
    validateList(name, extra);
    remaining.delete(name);
    const expected = [...shared, ...extra];
    if (new Set(expected).size !== expected.length) throw new Error(`Duplicate keywords for ${name}.`);
    if (same(keywords, expected)) continue;

    updates.push({ file, name, content: json({ ...manifest, keywords: expected }) });
  }
  if (remaining.size) throw new Error(`Unknown packages: ${[...remaining.keys()].join(', ')}`);
  return updates;
}

function main(args) {
  if (args.length > 1 || (args.length && args[0] !== '--check')) {
    throw new Error('Usage: node scripts/sync-package-keywords.cjs [--check]');
  }
  // Validate every entry before writing the first manifest.
  const updates = planUpdates();
  if (args[0] === '--check') {
    if (updates.length) {
      const names = updates.map(({ name }) => name).join(', ');
      throw new Error(`Stale keywords for ${names}. Run npm run keywords:sync.`);
    }
    return;
  }
  for (const { file, content } of updates) {
    fs.writeFileSync(file, content);
    console.log(`Updated ${file}`);
  }
}

try {
  main(process.argv.slice(2));
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
