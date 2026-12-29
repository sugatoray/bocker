#!/usr/bin/env node
'use strict';

// Reads `bocker --help` of an installed desktop client on standard input and
// checks that it lists every command, by the names in src/cli.json. The
// wording and layout may change freely. The desktop workflow runs it.

const fs = require('node:fs');
const path = require('node:path');

const cli = JSON.parse(fs.readFileSync(path.join(__dirname, '..', 'src', 'cli.json'), 'utf8'));
const commands = cli.subcommands.map((command) => command.name);
const hidden = (name) => name.startsWith('internal-') || name === 'guest-agent';

// A list is an indented line: a name with its description after two spaces,
// or a row of names.
const listed = new Set();
for (const line of fs.readFileSync(0, 'utf8').split(/\r?\n/)) {
  if (!/^\s+\S/.test(line)) continue;
  for (const cell of line.trim().split(/\s{2,}/)) listed.add(cell);
}

const missing = commands.filter((name) => !hidden(name) && !listed.has(name)).sort();
const internal = commands.filter((name) => hidden(name) && listed.has(name)).sort();
if (missing.length) console.error(`bocker --help doesn't list: ${missing.join(', ')}`);
if (internal.length) console.error(`bocker --help lists internal commands: ${internal.join(', ')}`);
process.exitCode = missing.length || internal.length ? 1 : 0;
