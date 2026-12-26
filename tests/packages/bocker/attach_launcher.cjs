'use strict';

const test = require('node:test');
const assert = require('node:assert/strict');
const fs = require('node:fs');
const path = require('node:path');
const { spawn } = require('node:child_process');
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
