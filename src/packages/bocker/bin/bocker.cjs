#!/usr/bin/env node
'use strict';

const { spawn } = require('node:child_process');
const { constants } = require('node:os');
const path = require('node:path');
const { locate, locateBuildkit, locateGuest } = require('./platform.cjs');

const key = `${process.platform}-${process.arch}`;
const found = locate(key, path.join(__dirname, '..'));
if (found.binary && !process.env.BOCKER_BUILDKIT_PACKAGE_PATH) {
  const buildkit = locateBuildkit(key, path.join(__dirname, '..'));
  if (buildkit) process.env.BOCKER_BUILDKIT_PACKAGE_PATH = buildkit;
}
if (found.binary && !process.env.BOCKER_GUEST_IMAGE_PACKAGE_PATH) {
  const guest = locateGuest(key, path.join(__dirname, '..'));
  if (guest) process.env.BOCKER_GUEST_IMAGE_PACKAGE_PATH = guest;
}
const native = found.binary;
const args = process.argv.slice(2);
const attach = args[0] === 'attach' || (args[0] === 'container' && args[1] === 'attach');

if (!native) {
  console.error(`bocker: ${found.message.replaceAll('\n', '\nbocker: ')}`);
  process.exitCode = 125;
} else if (attach && typeof process.execve === 'function') {
  // Preserve the original PID and deliver terminal signals exactly once.
  process.execve(native, [native, ...args], process.env);
} else {
  const child = spawn(native, args, { stdio: 'inherit' });
  // Match the native attach client: forward catchable signals except child,
  // pipe, urgent-data and window events and synchronous faults.
  const proxied = [
    'SIGHUP',
    'SIGINT',
    'SIGQUIT',
    'SIGABRT',
    'SIGUSR1',
    'SIGUSR2',
    'SIGALRM',
    'SIGTERM',
    'SIGSTKFLT',
    'SIGCONT',
    'SIGTSTP',
    'SIGTTIN',
    'SIGTTOU',
    'SIGXCPU',
    'SIGXFSZ',
    'SIGVTALRM',
    'SIGPROF',
    'SIGIO',
    'SIGPWR',
  ];
  const signals = attach ? proxied.filter((signal) => signal in constants.signals) : ['SIGTERM'];
  const handlers = signals.map((signal) => [signal, () => child.kill(signal)]);
  for (const [signal, handler] of handlers) process.on(signal, handler);
  const cleanup = () => {
    for (const [signal, handler] of handlers) process.off(signal, handler);
  };
  child.once('error', (error) => {
    cleanup();
    console.error(`bocker: ${error.message}`);
    process.exitCode = 125;
  });
  child.once('exit', (code, signal) => {
    cleanup();
    process.exitCode = code ?? 128 + constants.signals[signal];
  });
}
