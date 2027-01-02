#!/usr/bin/env node
// Write the CLI reference of the docs site (docs/docsite/reference/cli.md) from
// the help that the CLI tour recorded (docs/cli-tour/recording.json), so the
// page shows exactly what `bocker <command> --help` prints.
//
// Usage (from src/packages/bocker/):
//   node scripts/docs/build-cli-reference.mjs          write the page (npm run docs:cli at the root)
//   node scripts/docs/build-cli-reference.mjs --check  exit 1 if the page is out of date
//
// To refresh the help itself, record it again first:
//   npm run tour:help -- PATH_TO_BOCKER   (at the repository root)
// Used only to build the docs, so it is not published.

import { readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const PKG_DIR = resolve(HERE, '..', '..');
const RECORDING = join(PKG_DIR, 'docs', 'cli-tour', 'recording.json');
export const PAGE = join(PKG_DIR, 'docs', 'docsite', 'reference', 'cli.md');

// biome-ignore lint/suspicious/noControlCharactersInRegex: terminal escapes start with ESC
const plain = (text) => text.replace(/\x1b\[[0-9;]*[A-Za-z]/g, '');

/** GitHub's heading anchor for "`bocker a b`": bocker-a-b. */
export const anchor = (words) =>
  ['bocker', ...words]
    .join('-')
    .toLowerCase()
    .replace(/[^a-z0-9 _-]/g, '');

/** The first line of a help text: what the command does. */
const summary = (help) => help.split('\n')[0].trim();

/** The subcommands that a help text lists under "Commands:", without `help`. */
export function subcommands(help) {
  const block = /^Commands:\n([\s\S]*?)(?:\n\n|(?![\s\S]))/m.exec(help);
  if (!block) return [];
  return [...block[1].matchAll(/^ {2}(\S+)[ \t]*(.*)$/gm)]
    .map(([, name, text]) => ({ name, text: text.trim() }))
    .filter((c) => c.name !== 'help');
}

/** The page's Markdown, from the recorded help ({ version, date, text: { "": ..., "run": ... } }). */
export function render(help) {
  const text = Object.fromEntries(Object.entries(help.text).map(([k, v]) => [k, plain(v)]));
  const root = text[''];
  if (!root) throw new Error(`${RECORDING}: the help of bocker itself is missing`);
  const out = [];
  out.push('# CLI reference');
  out.push('');
  out.push(
    `Every command of \`bocker\` ${help.version}, with the help that \`bocker <command> --help\` prints; this page is exhaustive and generated, so don't edit it by hand.`,
  );
  out.push('');
  out.push(
    "Commands and options follow Docker's where Bocker has them. Each command's entry shows its usage, arguments and options, with defaults and accepted values in square brackets. Exit codes are in [Errors and exit codes](errors.md#exit-codes).",
  );
  out.push('');
  out.push('> [!NOTE]');
  out.push(
    `> This page is built from the help recorded for the [CLI tour](../../cli-tour/README.md) on ${help.date}. To refresh it, record the help again (\`npm run tour:help -- PATH_TO_BOCKER\` at the repository root), then \`npm run docs:cli\`.`,
  );
  out.push('');
  out.push('## Commands');
  out.push('');
  out.push('| Command | What it does |');
  out.push('| --- | --- |');
  for (const c of subcommands(root))
    out.push(
      `| [\`${c.name}\`](#${anchor([c.name])}) | ${(c.text || help.text[c.name]?.split('\n')[0] || '').replace(/\|/g, '\\|')} |`,
    );
  out.push('');
  out.push('## `bocker`');
  out.push('');
  out.push(summary(root));
  out.push('');
  out.push('```text');
  out.push(root.trimEnd());
  out.push('```');

  const visit = (words) => {
    const key = words.join(' ');
    const help = text[key];
    if (help === undefined) throw new Error(`${RECORDING}: no help recorded for bocker ${key}`);
    out.push('');
    out.push(`${words.length === 1 ? '##' : '###'} \`bocker ${key}\``);
    out.push('');
    // A help can start with the usage line when the command has no description.
    const first = summary(help);
    if (!first.startsWith('Usage:')) {
      out.push(first.endsWith('.') ? first : `${first}.`);
      out.push('');
    }
    const subs = subcommands(help);
    if (subs.length) {
      out.push(`Subcommands: ${subs.map((s) => `[\`${s.name}\`](#${anchor([...words, s.name])})`).join(' · ')}`);
      out.push('');
    }
    out.push('```text');
    out.push(help.trimEnd());
    out.push('```');
    for (const s of subs) visit([...words, s.name]);
  };
  for (const c of subcommands(root)) visit([c.name]);

  const listed = new Set(['']);
  const mark = (words) => {
    listed.add(words.join(' '));
    for (const s of subcommands(text[words.join(' ')] ?? '')) mark([...words, s.name]);
  };
  for (const c of subcommands(root)) mark([c.name]);
  const extra = Object.keys(text).filter((k) => !listed.has(k));
  if (extra.length) throw new Error(`recorded help that no "Commands:" list reaches: ${extra.join(', ')}`);

  out.push('');
  out.push(
    'See also: [Environment variables](environment.md) · [Errors and exit codes](errors.md) · [Differences from Docker](../concepts/docker-differences.md)',
  );
  out.push('');
  return out.join('\n');
}

export function main(argv = process.argv.slice(2)) {
  const check = argv.includes('--check');
  const unknown = argv.filter((a) => a !== '--check');
  if (unknown.length) throw new Error(`unknown argument: ${unknown[0]}\nusage: build-cli-reference.mjs [--check]`);
  const { help } = JSON.parse(readFileSync(RECORDING, 'utf8'));
  const page = render(help);
  if (check) {
    let current = '';
    try {
      current = readFileSync(PAGE, 'utf8');
    } catch {}
    if (current !== page) {
      console.error(`${PAGE} is out of date. Run node scripts/docs/build-cli-reference.mjs in src/packages/bocker/.`);
      return 1;
    }
    console.error(`${PAGE} is current`);
    return 0;
  }
  writeFileSync(PAGE, page);
  console.error(`wrote ${PAGE} (${Object.keys(help.text).length} commands)`);
  return 0;
}

if (process.argv[1] && resolve(process.argv[1]) === fileURLToPath(import.meta.url)) {
  try {
    process.exitCode = main();
  } catch (err) {
    console.error(err.message);
    process.exitCode = 1;
  }
}
