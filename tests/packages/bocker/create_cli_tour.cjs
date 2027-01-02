'use strict';

// scripts/create-cli-tour.cjs: the CLI tour page in docs/cli-tour/.
// Run with: node --test tests/packages/bocker/create_cli_tour.cjs

const test = require('node:test');
const assert = require('node:assert/strict');
const { spawnSync } = require('node:child_process');
const fs = require('node:fs');
const os = require('node:os');
const path = require('node:path');

const pkgRoot = path.resolve(__dirname, '../../../src/packages/bocker');
const script = path.join(pkgRoot, 'scripts/create-cli-tour.cjs');
const tour = require(script);
const pkg = JSON.parse(fs.readFileSync(path.join(pkgRoot, 'package.json'), 'utf8'));

const recording = {
  help: { version: '9.8.7', date: '2026-01-02', text: { '': 'Top\n', ps: '\x1b[1mbocker ps\x1b[0m <NAME>\n' } },
  sessions: {
    version: '9.8.6',
    date: '2026-01-01',
    list: [{ id: 'one', title: 'One', entries: [{ command: 'bocker ps', output: '</script><b>x</b>\n', exit: 3 }] }],
  },
};

/** The data that a page carries. */
const pageData = (html) => JSON.parse(/<script type="application\/json" id="data">(.*?)<\/script>/s.exec(html)[1]);

/** A folder with a stand-in `bocker`, a shell script; removed after the test. */
function standIn(t, body) {
  const dir = fs.mkdtempSync(path.join(os.tmpdir(), 'cli-tour-test-'));
  t.after(() => fs.rmSync(dir, { recursive: true, force: true }));
  const bocker = path.join(dir, 'bocker');
  fs.writeFileSync(bocker, `#!/bin/sh\nLOG='${dir}/log'\n${body}`, { mode: 0o755 });
  return { dir, bocker };
}

const HELP = `
case "$*" in
--version) echo 'bocker 1.2.3' ;;
--help) printf 'Top\\n\\nCommands:\\n  ps     List\\n  image  Manage\\n  help   Print\\n\\nOptions:\\n  -h, --help\\n' ;;
'ps --help') printf '%s\\n' "ps [$BOCKER_SECRET][$CLICOLOR_FORCE]" ;;
'image --help') printf '\\033[1mCommands:\\033[0m\\n  \\033[1mls\\033[0m  List\\n' ;;
'image ls --help') echo 'List images' ;;
`;

test('the committed page matches the recording and the template', () => {
  assert.deepEqual(tour.stale(), [], 'run npm run tour at the repository root');
});

test('the committed help has every command and option of src/cli.json', () => {
  assert.deepEqual(tour.drift(), [], 'run npm run tour:help -- PATH_TO_BOCKER at the repository root');
});

test('the committed recording has every session and command of sessions.yaml', () => {
  const { sessions } = tour.loadConfig();
  const list = (all) => all.map(({ id, title, entries }) => [id, title, entries.map(({ command }) => command)]);
  assert.deepEqual(list(tour.loadRecording().sessions.list), list(sessions));
});

test('a new command or option in the grammar is reported, internal and help commands are not', () => {
  const cli = {
    subcommands: [
      { name: 'ps', options: [{ long: 'all' }] },
      { name: 'image', subcommands: [{ name: 'ls' }, { name: 'help' }] },
      { name: 'internal-x', options: [{ long: 'y' }] },
    ],
  };
  assert.deepEqual(tour.drift(recording, cli), ['bocker ps --all', 'bocker image', 'bocker image ls']);
  const help = { ...recording.help, text: { ps: '  --all-of-it' } };
  assert.ok(tour.drift({ help }, cli).includes('bocker ps --all'), 'a longer option is another option');
});

test('the page is one file that shows both versions and keeps output as text', () => {
  const html = tour.render(recording);
  assert.ok(html.includes('<h1>bocker 9.8.7</h1>'));
  assert.ok(html.includes('9.8.6'));
  assert.doesNotMatch(html, /\{\{ \w+ \}\}/);
  assert.doesNotMatch(html, /<(script|img)[^>]* src=/);
  assert.ok(!html.includes('</script><b>x'));
  const data = pageData(html);
  assert.deepEqual(data.sessions[0].entries[0], {
    command: 'bocker ps',
    output: '&lt;/script&gt;&lt;b&gt;x&lt;/b&gt;',
    exit: 3,
  });
  assert.equal(data.help.ps, '<b>bocker ps</b> &lt;NAME&gt;');
});

test('terminal colours become markup, other escapes are dropped', () => {
  const { ansiToHtml } = tour;
  assert.equal(ansiToHtml('\x1b[1m\x1b[31merror:\x1b[0m a<b'), '<b class="red">error:</b> a&lt;b');
  assert.equal(ansiToHtml('\x1b[1m\x1b[4mUsage:\x1b[0m'), '<b class="line">Usage:</b>');
  assert.equal(ansiToHtml('\x1b[33m--x\x1b[0m\x1b[2K'), '<span class="yellow">--x</span>');
  assert.equal(ansiToHtml('\x1b[1;32mok\x1b[m'), '<b class="green">ok</b>');
});

test('help is recorded for every nested command, without values from the environment', (t) => {
  const { bocker } = standIn(t, `${HELP}*) exit 9 ;;\nesac\n`);
  process.env.BOCKER_SECRET = 'secret';
  t.after(() => delete process.env.BOCKER_SECRET);
  const help = tour.recordHelp(bocker);
  assert.equal(help.version, '1.2.3');
  assert.match(help.date, /^\d{4}-\d\d-\d\d$/);
  assert.deepEqual(Object.keys(help.text), ['', 'ps', 'image', 'image ls']);
  assert.equal(help.text.ps, 'ps [][1]\n');
});

test('sessions run in a store of their own, and private names are replaced', (t) => {
  const { dir, bocker } = standIn(
    t,
    `case "$1" in
--version) echo 'bocker 1.2.3' ;;
info) echo " Name: $(hostname)"; echo " Docker Root Dir: $BOCKER_HOME"; echo "$BOCKER_HOME" >"$LOG" ;;
fail) echo oops >&2; exit 2 ;;
long) seq 1 9 ;;
esac
`,
  );
  const sessions = tour.recordSessions(bocker, {
    folder: 'app',
    files: { 'a.txt': 'from a file\n' },
    sessions: [
      {
        id: 'one',
        title: 'One',
        entries: [
          { command: 'bocker info' },
          { command: 'bocker fail', exit: 2 },
          { command: 'cat a.txt; basename "$PWD"' },
          { command: 'bocker long', shorten: true },
        ],
      },
    ],
  });
  assert.equal(sessions.version, '1.2.3');
  const [info, fail, file, long] = sessions.list[0].entries;
  assert.equal(info.output, ' Name: my-computer\n Docker Root Dir: /home/me/.local/share/bocker\n');
  assert.deepEqual(fail, { command: 'bocker fail', output: 'oops\n', exit: 2 });
  assert.equal(file.output, 'from a file\napp\n');
  assert.equal(long.output, '1\n2\n[3 more lines]\n6\n7\n8\n9\n');
  const store = fs.readFileSync(path.join(dir, 'log'), 'utf8').trim();
  assert.ok(!fs.existsSync(store), 'the store is removed');
});

test('an unexpected exit status stops the recording, and the store is still removed', (t) => {
  const { dir, bocker } = standIn(
    t,
    `case "$1" in
--version) echo 'bocker 1.2.3' ;;
ps) echo "$BOCKER_HOME" >"$LOG"; echo 'no runtime' >&2; exit 125 ;;
esac
`,
  );
  const config = { folder: 'app', files: {}, sessions: [{ id: 'a', title: 'A', entries: [{ command: 'bocker ps' }] }] };
  assert.throws(() => tour.recordSessions(bocker, config), /`bocker ps` ended with 125, not 0:\nno runtime/);
  assert.ok(!fs.existsSync(fs.readFileSync(path.join(dir, 'log'), 'utf8').trim()));
});

test('a bad argument or a missing binary fails with a message, and writes nothing', () => {
  const files = ['recording.json', 'cli-tour.html'].map((name) => path.join(pkgRoot, 'docs/cli-tour', name));
  const before = files.map((file) => fs.readFileSync(file, 'utf8'));
  const run = (...args) => spawnSync(process.execPath, [script, ...args], { encoding: 'utf8' });
  assert.match(run('--nope').stderr, /^Usage: /);
  const missing = run('--record-help', '/no/such/bocker');
  assert.equal(missing.status, 1);
  assert.match(missing.stderr, /^Cannot run \/no\/such\/bocker/);
  assert.deepEqual(
    files.map((file) => fs.readFileSync(file, 'utf8')),
    before,
  );
});

test('the page loads nothing from another website', () => {
  const html = tour.render(recording);
  assert.doesNotMatch(html, /<link\b|@import|url\(["']?(https?:)?\/\//);
  // `bocker ui` has the fonts at this address, and a clone of the repository has the files.
  const fonts = [...html.matchAll(/url\("?([^")]+\.woff2)"?\)/g)].map(([, url]) => url);
  assert.equal(fonts.length, 4);
  for (const url of fonts) {
    const file = url.startsWith('/fonts/')
      ? path.join(pkgRoot, 'src/desktop/ui', url)
      : path.join(pkgRoot, 'docs/cli-tour', url);
    assert.ok(fs.existsSync(file), url);
  }
});

test('the npm package has the page, which Bocker is compiled with, and not its sources', () => {
  const inside = (file) => pkg.files.some((entry) => file === entry || file.startsWith(`${entry}/`));
  assert.ok(inside('docs/cli-tour/cli-tour.html'));
  for (const file of ['docs/cli-tour/recording.json', 'scripts/create-cli-tour.cjs']) assert.ok(!inside(file), file);
});
