# Licensing of the npm packages

This note explains how the npm packages declare their licences, and why the VM image packages are different.

## Declaring licences in `package.json`

npm has no equivalent of conda-forge's list of licence files. `package.json` has one `license` field, and it holds a single [SPDX licence expression](https://spdx.github.io/spdx-spec/v2.3/SPDX-license-expressions/):

- `"(MIT OR Apache-2.0)"`: the user may choose either licence.
- `"(MIT AND BSD-3-Clause)"`: all of them apply at once, as when a package bundles code under several licences.
- `"Apache-2.0 WITH LLVM-exception"`: a licence with an exception. Use the `-only` and `-or-later` forms (`GPL-2.0-only`) and group with parentheses.
- `"SEE LICENSE IN <file>"`: when an expression isn't practical, because there are too many licences or a custom one.
- `"UNLICENSED"`: no rights granted. Use it only for code nobody else may use.

The old `"licenses": [{ "type": ..., "url": ... }]` array is deprecated, and npm warns about it.

**Licence files.** `package.json` cannot point to licence files.

- npm always packs a top-level `LICENSE` or `LICENCE` file, whatever `"files"` says.
- You must list any other licence text in `"files"`, such as a `licenses/` folder or a notice file.
- The README, a notice file or a `SEE LICENSE IN` value tells people where the text is.

**Tools read only the field.** npmjs.com, `license-checker`, Snyk and company allow-lists read the `license` field, not the files. Whatever the field says is what a scanner treats as the licence of everything in the package.

**SBOMs.** An SBOM file (SPDX or CycloneDX JSON) in the package gives a machine-readable list of everything inside. Bocker does not ship one yet. `npm sbom` covers only npm dependencies, not bundled binaries, so the build of Bocker must generate it.

## Bocker's packages

The rule for every package is the same: the field must describe the whole package truthfully.

| Package | `license` | Licence files in the package |
|---|---|---|
| `@sugatoray-ai/bocker` | `Apache-2.0` | `LICENSE` |
| `@bocker/<platform>` (6) | `Apache-2.0` | `LICENSE`, `licenses/`, `THIRD_PARTY.md` |
| `@bocker/buildkit` and `@bocker/buildkit-linux-<arch>` (3) | `Apache-2.0` | `LICENSE`, `THIRD_PARTY.md`; the Linux packages add `buildkit-LICENSE`, `rootlesskit-LICENSE` and `licenses/` |
| `@bocker/vm-<platform>` (4) | `SEE LICENSE IN THIRD_PARTY.md` | `LICENSE`, `licenses/`, `THIRD_PARTY.md` |
| `@bocker/backend-qemu-win32-x64` (planned, not published) | `SEE LICENSE IN THIRD_PARTY.md`: QEMU (`GPL-2.0-only`) and the VM image | `LICENSE`, `licenses/` (with `licenses/qemu/`), `THIRD_PARTY.md` |

Where the pieces come from:

- **`LICENSE`:** every package folder has a copy of the `LICENSE` of the repository (Apache-2.0). Edit only the root `LICENSE`.
  - `scripts/sync-platform-packages.cjs` writes the copies, and `--check` reports a stale one.
  - Staging keeps the copy. The prepack check refuses the main package without it.
- **`license` fields:** the main package's `license` field is copied into the six platform packages by the same script. `scripts/platform-packages.cjs` fixes the BuildKit (`Apache-2.0`) and guest (`SEE LICENSE IN THIRD_PARTY.md`) values.
- **`licenses/` and `THIRD_PARTY.md`:** `scripts/licenses.py` writes the bundled licence texts into `licenses/` during the build. `THIRD_PARTY.md` lists and links them.

### Why the platform packages say Apache-2.0

The usual npm practice has two parts:

- Put the licence of the package itself in the field.
- Keep the licences of bundled code in notice files.

This assumes that the package is mainly the publisher's own code, with some dependencies bundled in. It fits these packages:

- They hold the `bocker` binary (Apache-2.0) and youki or vfkit (also Apache-2.0).
- The binary statically links crates under MIT, BSD and other permissive licences. Their texts are in `licenses/` and `THIRD_PARTY.md`.

A strict alternative would be an expression such as `(Apache-2.0 AND MIT AND BSD-3-Clause)`, but common practice does not require it.

### Why the VM image packages say `SEE LICENSE IN THIRD_PARTY.md`

A VM image package is a small Linux distribution, mostly other people's code and much of it GPL. `scripts/build-guest.sh` builds it from:

- **Alpine's kernel**, under `GPL-2.0-only`. This is the largest file.
- **Alpine's userland:** BusyBox (GPL-2.0), musl (MIT), OpenSSL and other packages under a mix of licences.
- **Bocker's own parts:** the `bocker` engine, youki, `buildkitd`, `buildctl` and `rootlesskit` (Apache-2.0), and the scripts from `guest/`.

Bocker's own code is a small part of what is inside, so "the package's own licence" would not describe the package. Labelling it `Apache-2.0` would also mislead the tools that read only the field:

- **Scanners would approve it.** A policy that allows only permissive licences would accept a package that ships a GPL kernel.
- **The GPL terms still apply,** including making the source available. The VM packages meet them with the source bundle (`bocker-vm-sources.tar` on the GitHub release) and the written offer in `THIRD_PARTY.md`. The `SEE LICENSE IN` value sends people there.

**Precedent.** npm packages that mainly ship someone else's binary usually label the binary's licence, not the wrapper's. For example, `ffmpeg-static` says `GPL-3.0-or-later`, not MIT.

**Why not an SPDX expression.** An exact expression such as `(Apache-2.0 AND GPL-2.0-only AND MIT AND ...)` would have to list every Alpine package's licence. It would be wrong as soon as the image changed, and an incomplete expression is worse than a pointer to the full list. The VM packages' `LICENSE` file covers Bocker's own packaging only.

**Decision (December 2026):** the VM image packages keep `SEE LICENSE IN THIRD_PARTY.md`. The test "every package is Apache-2.0 and carries the repository LICENSE" in `tests/packages/bocker/platform_packages.cjs` enforces both values.
