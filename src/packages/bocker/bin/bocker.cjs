#!/usr/bin/env node
'use strict';

const fs = require('node:fs');
const { spawn } = require('node:child_process');
const { constants } = require('node:os');
const path = require('node:path');

const platform = `${process.platform}-${process.arch}`;
const native = path.join(__dirname, '..', 'native', platform, 'bocker');

if (!fs.existsSync(native)) {
  console.error(`bocker: No packaged binary for ${platform}. This release supports Linux x64.`);
  process.exitCode = 125;
} else {
  const child = spawn(native, process.argv.slice(2), { stdio: 'inherit' });
  const onTerminate = () => child.kill('SIGTERM');
  process.on('SIGTERM', onTerminate);
  child.once('error', (error) => {
    process.off('SIGTERM', onTerminate);
    console.error(`bocker: ${error.message}`);
    process.exitCode = 125;
  });
  child.once('exit', (code, signal) => {
    process.off('SIGTERM', onTerminate);
    process.exitCode = code ?? (128 + constants.signals[signal]);
  });
}
