'use strict';

// The check of an installed desktop client's help: scripts/check-help.cjs.
// Run with: node --test tests/packages/bocker/check_help.cjs

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { spawnSync } = require('node:child_process');

const repo = path.resolve(__dirname, '../../..');
const pkg = path.join(repo, 'src/packages/bocker');
const script = path.join(pkg, 'scripts', 'check-help.cjs');
const cli = JSON.parse(fs.readFileSync(path.join(pkg, 'src', 'cli.json'), 'utf8'));

const check = (help) => spawnSync(process.execPath, [script], { encoding: 'utf8', input: help });
const names = cli.subcommands
  .map((command) => command.name)
  .filter((name) => !name.startsWith('internal-') && name !== 'guest-agent');

test('accepts help that lists every command, whatever the wording and layout', () => {
  for (const help of [
    `Usage: bocker\n\nCommands:\n${names.map((name) => `  ${name}  Some text`).join('\n')}\n`,
    `Reworded.\r\n  ${names.join('  ')}\r\n`,
  ]) {
    const result = check(help);
    assert.equal(result.status, 0, result.stderr);
  }
});

test('names the commands that the help leaves out', () => {
  // A command named in a sentence isn't listed, nor is one inside a word.
  const listed = names.filter((name) => !['run', 'ps'].includes(name)).join('  ');
  const result = check(`Use \`bocker run\` to run containers; ps too.\n  ${listed}\n`);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /doesn't list: ps, run$/m);
});

test('refuses internal commands and empty help', () => {
  const result = check(`  ${names.join('  ')}  internal-relay\n`);
  assert.equal(result.status, 1);
  assert.match(result.stderr, /internal-relay/);
  assert.equal(check('').status, 1);
});

test('the desktop workflow checks the help with it, not with a phrase', () => {
  const workflow = fs.readFileSync(path.join(repo, '.github/workflows/bocker-desktop.yml'), 'utf8');
  assert.equal(workflow.match(/node scripts\/check-help\.cjs < help\.txt/g)?.length, 2);
  assert.doesNotMatch(workflow, /grep .*help\.txt/);
});
