'use strict';

// The docs site: docs/docsite/, scripts/docs/ and .github/workflows/bocker-docs.yml.
// Run with: node --test tests/packages/bocker/docs_site.cjs

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const repoRoot = path.resolve(__dirname, '../../..');
const pkgRoot = path.join(repoRoot, 'src/packages/bocker');
const docs = path.join(pkgRoot, 'docs/docsite');
const script = (name) => import(path.join(pkgRoot, 'scripts/docs', name));
const recording = () => JSON.parse(fs.readFileSync(path.join(pkgRoot, 'docs/cli-tour/recording.json'), 'utf8'));

test('the CLI reference has an entry for every command whose help the CLI tour recorded', async () => {
  const { render, anchor } = await script('build-cli-reference.mjs');
  const { help } = recording();
  const page = render(help);
  for (const key of Object.keys(help.text).filter(Boolean)) {
    assert.match(page, new RegExp(`^#{2,3} \`bocker ${key}\`$`, 'm'), `no entry for bocker ${key}`);
  }
  // Every link in the commands table reaches a heading.
  const headings = new Set(
    [...page.matchAll(/^#{2,3} `(bocker[^`]*)`$/gm)].map(([, h]) => anchor(h.split(' ').slice(1))),
  );
  for (const [, target] of page.matchAll(/\]\(#(bocker[^)]*)\)/g))
    assert.ok(headings.has(target), `no heading for #${target}`);
});

test('the CLI reference refuses recorded help that no "Commands:" list reaches', async () => {
  const { render } = await script('build-cli-reference.mjs');
  const { help } = recording();
  assert.throws(() => render({ ...help, text: { ...help.text, 'no-such-command': 'Nothing\n' } }), /no-such-command/);
});

test('the one-page docs have a tab for each section of the landing page, with every page', async () => {
  const { build } = await script('build-docs-html.mjs');
  const { html, count } = build(docs, { banner: null, version: '0.0.0-test' });
  const markdown = fs.readdirSync(docs, { recursive: true }).filter((file) => String(file).endsWith('.md'));
  assert.equal(count, markdown.length);
  const sections = [...fs.readFileSync(path.join(docs, 'README.md'), 'utf8').matchAll(/^### (.+)$/gm)].length;
  const data = JSON.parse(/\{"tabs":[\s\S]*?\}(?=;?\s*\n)/.exec(html)[0].replaceAll('<\\/', '</'));
  assert.equal(data.tabs.length, sections + 1); // and Home
  assert.match(
    data.repoBase,
    /^https:\/\/github\.com\/sugatoray\/bocker\/blob\/master\/src\/packages\/bocker\/docs\/docsite\/$/,
  );
  assert.match(html, /<title>Bocker documentation<\/title>/);
  assert.doesNotMatch(html, /aiskills/i);
});

test('the site shows only releases whose tag has the docs site', async () => {
  const { plan, releaseTags } = await script('build-site.mjs');
  assert.deepEqual(
    releaseTags(['bocker-v0.9.0', 'bocker-v0.10.0', 'other-v1.0.0', 'bocker-v0.10.0-dev']).map((t) => t.version),
    ['0.10.0', '0.9.0'],
  );
  // A release: the working tree at the root, older releases under v/.
  assert.deepEqual(
    plan({ version: '0.37.0', tags: ['bocker-v0.36.0'] }).map((p) => [p.kind, p.path]),
    [
      ['latest', ''],
      ['older', 'v/0.36.0/'],
    ],
  );
  // No tag with the docs site yet: only the working tree.
  assert.deepEqual(
    plan({ version: '0.36.0', tags: [] }).map((p) => [p.kind, p.path]),
    [['latest', '']],
  );
});

test('the docs workflow builds the site from paths that exist', () => {
  const workflow = fs.readFileSync(path.join(repoRoot, '.github/workflows/bocker-docs.yml'), 'utf8');
  for (const [, watched] of workflow.matchAll(/^ {6}- "([^"*]+?)(?:\/\*\*)?"$/gm)) {
    assert.ok(fs.existsSync(path.join(repoRoot, watched)), `the workflow watches ${watched}, which does not exist`);
  }
  for (const name of ['build-cli-reference.mjs', 'build-site.mjs'])
    assert.match(workflow, new RegExp(`scripts/docs/${name}`));
  assert.ok(fs.existsSync(path.join(repoRoot, '.agents/skills/create-lib-docs/scripts/check_docs.py')));
});

test('the docs pass the create-lib-docs check', { skip: spawnSync('python3', ['--version']).error }, () => {
  const check = path.join(repoRoot, '.agents/skills/create-lib-docs/scripts/check_docs.py');
  const { status, stdout, stderr } = spawnSync('python3', [check, docs], { encoding: 'utf8' });
  assert.equal(status, 0, stdout + stderr);
});
