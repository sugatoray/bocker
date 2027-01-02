'use strict';

// Package folders in src/platform-packages/ for code that doesn't exist yet.
// scripts/platform-packages.cjs leaves them out of folders(), so nothing
// syncs, bumps, stages or publishes them; their package.json has version
// 0.0.0 and their changelog only an Unreleased entry. This list is kept apart
// from platform-packages.cjs because that file goes into the VM image
// (scripts/check_vm_inputs.sh), and a planned package changes nothing there.
//
// @bocker/backend-qemu-win32-x64: QEMU for the planned qemu machine driver, built by
// scripts/build-qemu-windows.sh, with the VM image it boots. QEMU is GPL-2.0 and
// the image holds Alpine packages under the GPL and other licences, as
// @bocker/vm-* do.
const PLANNED = { 'bocker-backend-qemu-win32-x64': { license: 'SEE LICENSE IN THIRD_PARTY.md' } };

module.exports = { PLANNED };
