'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { spawn, spawnSync } = require('node:child_process');
const { once } = require('node:events');

const cases = [
  ['SIGUSR2', 42],
  ['SIGALRM', 43],
  ['SIGPWR', 44],
];
for (const args of [
  ['attach', 'job'],
  ['container', 'attach', 'job'],
])
  for (const [signal, code] of cases) {
    test(`npm forwards ${signal} to ${args.join(' ')}`, { timeout: 15000 }, async (t) => {
      const root = fs.mkdtempSync(path.join(__dirname, 'bocker-launch-'));
      t.after(() => fs.rmSync(root, { recursive: true, force: true }));
      const native = path.join(root, 'native', `${process.platform}-${process.arch}`);
      fs.mkdirSync(native, { recursive: true });
      fs.mkdirSync(path.join(root, 'bin'));
      const entry = path.join(root, 'bin/bocker.cjs');
      for (const file of ['bocker.cjs', 'platform.cjs']) {
        fs.copyFileSync(
          path.resolve(__dirname, '../../../src/packages/bocker/bin', file),
          path.join(root, 'bin', file),
        );
      }
      fs.writeFileSync(
        path.join(native, 'bocker'),
        `#!/usr/bin/env node
process.on('${signal}', () => process.exit(${code}));
setTimeout(() => process.exit(100), 4000);
console.log('ready');
`,
        { mode: 0o700 },
      );
      const launcher =
        args[0] === 'container' ? ['-e', 'process.execve = undefined; require(process.argv[1])', entry] : [entry];
      const child = spawn(process.execPath, [...launcher, ...args]);
      child.stderr.pipe(process.stderr);
      const exited = once(child, 'exit');
      await Promise.race([
        once(child.stdout, 'data'),
        exited.then(() => {
          throw new Error('Launcher exited before the workload started');
        }),
      ]);
      child.kill(signal);
      assert.deepEqual(await exited, [code, null]);
    });
  }

// Ctrl+C reaches every process of the terminal's foreground group. Bocker then
// stops its containers, and the shell must not get its prompt back before that.
// Python gives the launcher a terminal; `^C` (byte 3) is typed into it.
const inTerminal = `
import os, pty, sys
pid, terminal = pty.fork()
if pid == 0:
    os.execvp(sys.argv[1], sys.argv[1:])
seen = b''
typed = False
while True:
    try:
        data = os.read(terminal, 1024)
    except OSError:
        break
    if not data:
        break
    seen += data
    if b'ready' in seen and not typed:
        typed = True
        os.write(terminal, b'\\x03')
print(seen.decode(), 'status', os.waitstatus_to_exitcode(os.waitpid(pid, 0)[1]))
`;

function launcher(t, script) {
  const root = fs.mkdtempSync(path.join(__dirname, 'bocker-launch-'));
  t.after(() => fs.rmSync(root, { recursive: true, force: true }));
  const native = path.join(root, 'native', `${process.platform}-${process.arch}`);
  fs.mkdirSync(native, { recursive: true });
  fs.mkdirSync(path.join(root, 'bin'));
  for (const file of ['bocker.cjs', 'platform.cjs']) {
    fs.copyFileSync(path.resolve(__dirname, '../../../src/packages/bocker/bin', file), path.join(root, 'bin', file));
  }
  fs.writeFileSync(path.join(native, 'bocker'), script, { mode: 0o700 });
  return path.join(root, 'bin/bocker.cjs');
}

const stopsSlowly = `#!/usr/bin/env node
let signals = 0;
process.on('SIGINT', () => {
  signals += 1;
  if (signals === 1) setTimeout(() => { console.log('stopped after ' + signals); process.exit(7); }, 700);
});
setTimeout(() => process.exit(100), 8000);
console.log('ready');
`;

test('Ctrl+C waits until Bocker has stopped, and reaches it once', { timeout: 15000 }, (t) => {
  const entry = launcher(t, stopsSlowly);
  const args = ['-c', inTerminal, process.execPath, entry, 'compose', 'up'];
  const { stdout, stderr } = spawnSync('python3', args, { encoding: 'utf8' });
  assert.match(stdout, /stopped after 1\r?\n\s*status 7/, stderr);
});

test('without a terminal, SIGINT to the launcher reaches Bocker', { timeout: 15000 }, async (t) => {
  const child = spawn(process.execPath, [launcher(t, stopsSlowly), 'compose', 'up']);
  const exited = once(child, 'exit');
  await once(child.stdout, 'data');
  child.kill('SIGINT');
  assert.deepEqual(await exited, [7, null]);
});
