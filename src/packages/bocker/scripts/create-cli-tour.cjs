'use strict';

// Build the CLI tour, a single HTML page with recorded terminal sessions and
// the help of every command, from docs/cli-tour/: sessions.yaml (the commands
// to record), recording.json (what they printed) and template.html (design).
// Bocker is compiled with the page, which `bocker ui` serves at /cli-tour.
// This script is a maintainer tool and doesn't ship in the npm packages. Run it
// from the repository root:
//   npm run tour                    write the page from the recording
//   npm run tour:check              exit 1 if the page or the help is out of date
//   npm run tour:help -- BOCKER     record the help again, then write the page
//   npm run tour:record -- BOCKER   also run the sessions again (Linux, with network access)
// BOCKER is the program to record, by default the `bocker` on PATH.

const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');
const yaml = require('yaml');

const root = path.resolve(__dirname, '..');
const dir = path.join(root, 'docs', 'cli-tour');
const PAGE = path.join(dir, 'cli-tour.html');
const RECORDING = path.join(dir, 'recording.json');
const USAGE = 'Usage: node scripts/create-cli-tour.cjs [--check | --record [BOCKER] | --record-help [BOCKER]]';
const TIMEOUT = 120_000;

const read = (name) => fs.readFileSync(path.join(dir, name), 'utf8');
const loadConfig = () => yaml.parse(read('sessions.yaml'));
const loadRecording = () => JSON.parse(fs.readFileSync(RECORDING, 'utf8'));
const escapes = { '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' };
const esc = (text) => String(text).replace(/[&<>"]/g, (c) => escapes[c]);

// biome-ignore lint/suspicious/noControlCharactersInRegex: terminal escapes start with ESC
const ESCAPE = /(\x1b\[[0-9;]*[A-Za-z])/;
const CLASSES = { 4: 'line', 31: 'red', 32: 'green', 33: 'yellow' };

/** Terminal output as HTML: bold, underline and three colours; other escapes are dropped. */
function ansiToHtml(text) {
  let codes = [];
  return text
    .split(ESCAPE)
    .map((part, index) => {
      if (index % 2) {
        if (!part.endsWith('m')) return '';
        for (const code of part.slice(2, -1).split(';').map(Number)) codes = code ? [...codes, code] : [];
        return '';
      }
      const classes = codes.flatMap((code) => CLASSES[code] ?? []).join(' ');
      const tag = codes.includes(1) ? 'b' : 'span';
      if (!part || (tag === 'span' && !classes)) return esc(part);
      return `<${tag}${classes && ` class="${classes}"`}>${esc(part)}</${tag}>`;
    })
    .join('');
}

const plain = (text) =>
  text
    .split(new RegExp(ESCAPE, 'g'))
    .filter((_, index) => index % 2 === 0)
    .join('');

/** Commands that help leaves out, and `help` itself, which repeats the others. */
const hidden = (name) => name.startsWith('internal-') || ['guest-agent', 'help'].includes(name);

// Options that the CLI accepts and leaves out of its help on purpose (`hide = true`).
// src/cli.json doesn't mark them.
const HIDDEN_OPTIONS = new Set([
  'bocker compose logs --file',
  'bocker compose version --file',
  'bocker compose run --project-name',
  'bocker compose run --interactive',
  'bocker compose run --tty',
  'bocker compose rm --file',
  'bocker compose exec --interactive',
  'bocker compose exec --tty',
  'bocker compose commit --project-name',
  'bocker compose push --ignore-push-failures',
]);

/** The commands and options of src/cli.json that the recorded help lacks. */
function drift(
  recording = loadRecording(),
  cli = JSON.parse(fs.readFileSync(path.join(root, 'src/cli.json'), 'utf8')),
) {
  const missing = [];
  const visit = ({ options = [], subcommands = [] }, words) => {
    const text = recording.help.text[words.join(' ')];
    const name = ['bocker', ...words].join(' ');
    if (text === undefined) missing.push(name);
    else {
      const listed = new Set(plain(text).match(/--[a-z][a-z0-9-]*/g));
      for (const { long } of options) if (long && !listed.has(`--${long}`)) missing.push(`${name} --${long}`);
    }
    for (const command of subcommands) {
      if (!hidden(command.name)) visit(command, [...words, command.name]);
    }
  };
  visit(cli, []);
  return missing.filter((name) => !HIDDEN_OPTIONS.has(name));
}

const longDate = (date) =>
  new Date(`${date}T00:00:00Z`).toLocaleDateString('en-GB', { dateStyle: 'long', timeZone: 'UTC' });

function render({ help, sessions } = loadRecording()) {
  const html = (text) => ansiToHtml(text.trimEnd());
  const data = {
    sessions: sessions.list.map((session) => ({
      ...session,
      entries: session.entries.map((entry) => ({ ...entry, output: html(entry.output) })),
    })),
    help: Object.fromEntries(Object.entries(help.text).map(([name, text]) => [name, html(text)])),
  };
  const fill = {
    version: esc(help.version),
    command_count: Object.keys(help.text).filter(Boolean).length,
    help_date: longDate(help.date),
    sessions_version: esc(sessions.version),
    sessions_date: longDate(sessions.date),
    data_json: JSON.stringify(data).replaceAll('<', '\\u003c'),
  };
  return read('template.html').replace(/\{\{ (\w+) \}\}/g, (_, key) => {
    if (!(key in fill)) throw new Error(`template.html: {{ ${key} }} has no value`);
    return fill[key];
  });
}

const today = () => new Date().toISOString().slice(0, 10);

function versionOf(bocker) {
  const { stdout, error } = spawnSync(bocker, ['--version'], { encoding: 'utf8', timeout: TIMEOUT });
  const version = /^bocker (\S+)/.exec(stdout ?? '')?.[1];
  if (!version) throw new Error(`Cannot run ${bocker} --version${error ? `: ${error.message}` : ''}`);
  return version;
}

/** The help of every command, found by following the "Commands:" lists. */
function recordHelp(bocker) {
  const help = { version: versionOf(bocker), date: today(), text: {} };
  // Help shows the values of the variables that an option reads, so pass on only PATH.
  const env = { PATH: process.env.PATH, HOME: '/home/me', CLICOLOR_FORCE: '1' };
  const visit = (words) => {
    const { status, stdout, stderr } = spawnSync(bocker, [...words, '--help'], { encoding: 'utf8', env });
    if (status !== 0) throw new Error(`bocker ${words.join(' ')} --help failed:\n${stderr}`);
    help.text[words.join(' ')] = stdout;
    const list = /^Commands:\n((?: {2}.*\n)+)/m.exec(plain(stdout))?.[1] ?? '';
    for (const [, name] of list.matchAll(/^ {2}(\S+)/gm)) if (name !== 'help') visit([...words, name]);
  };
  visit([]);
  return help;
}

/** Long output cut to its first two and last four lines. */
function shorten(text) {
  const lines = text.trimEnd().split('\n');
  if (lines.length <= 7) return text;
  return `${[...lines.slice(0, 2), `[${lines.length - 6} more lines]`, ...lines.slice(-4)].join('\n')}\n`;
}

/** Runs the sessions in a new, empty store, so they never touch your containers. */
function recordSessions(bocker, { folder, files, sessions } = loadConfig()) {
  const version = versionOf(bocker);
  const temp = fs.mkdtempSync(path.join(os.tmpdir(), 'cli-tour-'));
  const [bin, home] = ['bin', 'home'].map((name) => path.join(temp, name));
  const cwd = path.join(home, folder);
  const store = path.join(home, '.local/share/bocker');
  const env = { ...process.env, HOME: home, BOCKER_HOME: store, CLICOLOR_FORCE: '1' };
  env.PATH = `${bin}${path.delimiter}${process.env.PATH}`;
  env.BOCKER_NETWORK_HOLDER_IDLE_MS = '1000'; // The helper of Compose's network then ends soon after.
  delete env.BOCKER_HOST;
  const sh = (command) =>
    spawnSync('sh', ['-c', `{ ${command}\n} 2>&1`], { cwd, env, encoding: 'utf8', input: '', timeout: TIMEOUT });
  const hostname = os.hostname().replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
  const anonymous = (text) =>
    text.replaceAll(home, '/home/me').replace(new RegExp(`^(\\s*Name:\\s+)${hostname}$`, 'gm'), '$1my-computer');

  try {
    fs.mkdirSync(cwd, { recursive: true });
    fs.mkdirSync(bin);
    fs.symlinkSync(bocker, path.join(bin, 'bocker'));
    for (const [name, text] of Object.entries(files)) fs.writeFileSync(path.join(cwd, name), text);
    const list = sessions.map(({ id, title, entries }) => ({
      id,
      title,
      entries: entries.map(({ command, exit = 0, wait_seconds: wait, shorten: cut }) => {
        if (wait) spawnSync('sleep', [String(wait)]);
        const { status, signal, stdout } = sh(command);
        const output = anonymous(stdout);
        if (status !== exit) throw new Error(`\`${command}\` ended with ${status ?? signal}, not ${exit}:\n${output}`);
        return { command, output: cut ? shorten(output) : output, exit };
      }),
    }));
    return { version, date: today(), list };
  } finally {
    // Bocker removes its own files: some belong to the user IDs of a container.
    sh('bocker rm -f $(bocker ps -aq); bocker system prune --all --volumes --force');
    fs.rmSync(temp, { recursive: true, force: true });
  }
}

/** The full path of the program to record. */
function findBocker(name = 'bocker') {
  const found = name.includes(path.sep)
    ? path.resolve(name)
    : process.env.PATH.split(path.delimiter)
        .map((folder) => path.join(folder, name))
        .find((file) => fs.existsSync(file));
  if (!found || !fs.existsSync(found)) throw new Error(`Cannot run ${name}: no such program`);
  return found;
}

/** The files that are out of date; empty when the page is current. */
const stale = () => (fs.existsSync(PAGE) && fs.readFileSync(PAGE, 'utf8') === render() ? [] : [path.basename(PAGE)]);

function write(file, text) {
  fs.writeFileSync(file, text);
  console.log(`Wrote ${path.relative(process.cwd(), file)}`);
}

function main([mode, bocker, ...rest]) {
  const records = ['--record', '--record-help'].includes(mode);
  if (rest.length || (mode && mode !== '--check' && !records) || (bocker && !records)) throw new Error(USAGE);
  if (mode === '--check') {
    const problems = [
      ...stale().map((file) => `Out of date: ${file}. Run npm run tour.`),
      ...drift().map((name) => `The recorded help lacks ${name}. Run npm run tour:help -- PATH_TO_BOCKER.`),
    ];
    if (problems.length) throw new Error(problems.join('\n'));
    return;
  }
  if (records) {
    const program = findBocker(bocker);
    const help = recordHelp(program);
    const sessions = mode === '--record' ? recordSessions(program) : loadRecording().sessions;
    write(RECORDING, `${JSON.stringify({ help, sessions }, null, 2)}\n`);
  }
  write(PAGE, render());
}

if (require.main === module) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    console.error(error.message);
    process.exitCode = 1;
  }
}

module.exports = { ansiToHtml, drift, loadConfig, loadRecording, recordHelp, recordSessions, render, stale };
