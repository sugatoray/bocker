#!/usr/bin/env node
'use strict';

const fs = require('node:fs');
const { spawn } = require('node:child_process');
const { constants } = require('node:os');
const path = require('node:path');

const platform = `${process.platform}-${process.arch}`;
const native = path.join(__dirname, '..', 'native', platform, 'bocker');
const args = process.argv.slice(2);
const attach = args[0] === 'attach' || (args[0] === 'container' && args[1] === 'attach');

if (!fs.existsSync(native)) {
  console.error(`bocker: No packaged binary for ${platform}. This release supports Linux x64.`);
  process.exitCode = 125;
} else if (attach && typeof process.execve === 'function') {
  // Preserve the original PID and deliver terminal signals exactly once.
  process.execve(native, [native, ...args], process.env);
} else {
  const child = spawn(native, args, { stdio: 'inherit' });
  const signals = attach
    ? ['SIGINT', 'SIGTERM', 'SIGHUP', 'SIGQUIT', 'SIGUSR1', 'SIGUSR2']
    : ['SIGTERM'];
  const handlers = signals.map(signal => [signal, () => child.kill(signal)]);
  for (const [signal, handler] of handlers) process.on(signal, handler);
  function cleanup() {
    for (const [signal, handler] of handlers) process.off(signal, handler);
  }
  child.once('error', (error) => {
    cleanup();
    console.error(`bocker: ${error.message}`);
    process.exitCode = 125;
  });
  child.once('exit', (code, signal) => {
    cleanup();
    process.exitCode = code ?? (128 + constants.signals[signal]);
  });
}
