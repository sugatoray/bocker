'use strict';

const { accessSync, constants } = require('node:fs');
const { execFileSync } = require('node:child_process');
const path = require('node:path');
const { version } = require('../package.json');

const native = path.resolve(__dirname, '../native/linux-x64');
for (const binary of ['bocker', 'youki']) {
  try {
    accessSync(path.join(native, binary), constants.X_OK);
  } catch {
    throw new Error(`Missing Linux binary ${binary}. Run scripts/build-linux-x64.sh before packing.`);
  }
}
if (execFileSync(path.join(native, 'bocker'), ['--version'], { encoding: 'utf8' }).trim() !== `bocker ${version}`) {
  throw new Error('The npm version and native bocker version must match.');
}
