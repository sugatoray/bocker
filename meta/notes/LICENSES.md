# Licensing of the npm packages

How the npm packages declare their licences, and why the guest image packages differ from the rest.

## Declaring licences in `package.json`

npm has no equivalent of conda-forge's list of licence files. `package.json` has one `license` field, and it holds a single [SPDX licence expression](https://spdx.github.io/spdx-spec/v2.3/SPDX-license-expressions/):

- `"(MIT OR Apache-2.0)"`: the user may choose either licence.
- `"(MIT AND BSD-3-Clause)"`: all of them apply at once, as when a package bundles code under several licences.
- `"Apache-2.0 WITH LLVM-exception"`: a licence with an exception. Use the `-only` and `-or-later` forms (`GPL-2.0-only`) and group with parentheses.
- `"SEE LICENSE IN <file>"`: when an expression isn't practical, because there are too many licences or a custom one.
- `"UNLICENSED"`: no rights granted. Use it only for code nobody else may use.

The old `"licenses": [{ "type": ..., "url": ... }]` array is deprecated, and npm warns about it.

**Licence files.** `package.json` cannot point to licence files. npm always packs a top-level `LICENSE` or `LICENCE` file, whatever `"files"` says. Any other licence text, such as a `licenses/` folder or a notice file, must be listed in `"files"`. People are pointed to it from the README, a notice file, or a `SEE LICENSE IN` value.

**Tools read only the field.** npmjs.com, `license-checker`, Snyk and company allow-lists read the `license` field, not the files. Whatever the field says is what a scanner treats as the licence of everything in the package.

**SBOMs.** For a machine-readable list of everything inside, ship an SBOM file (SPDX or CycloneDX JSON) in the package. `npm sbom` covers only npm dependencies, not bundled binaries, so Bocker's build would have to generate it. Bocker does not ship one yet.

## Bocker's packages

The rule for every package is the same: the field must describe the whole package truthfully.

| Package | `license` | Licence files in the package |
|---|---|---|
| `@sugatoray-ai/bocker` | `Apache-2.0` | `LICENSE` |
| `@bocker/<platform>` (6) | `Apache-2.0` | `LICENSE`, `licenses/`, `THIRD_PARTY.md` |
| `@bocker/buildkit` and `@bocker/buildkit-linux-<arch>` (3) | `Apache-2.0` | `LICENSE`, `THIRD_PARTY.md`; the Linux packages add `buildkit-LICENSE`, `rootlesskit-LICENSE` and `licenses/` |
| `@bocker/guest-<platform>` (4) | `SEE LICENSE IN THIRD_PARTY.md` | `LICENSE`, `licenses/`, `THIRD_PARTY.md` |

Where the pieces come from:

- **`LICENSE`:** every package folder has a copy of the repository's `LICENSE` (Apache-2.0). `scripts/sync-platform-packages.cjs` writes the copies, and `--check` reports a stale one. Staging keeps the copy, and the prepack check refuses the main package without it. Edit only the root `LICENSE`.
- **`license` fields:** the main package's `license` field is copied into the six platform packages by the same script. `scripts/platform-packages.cjs` fixes the BuildKit (`Apache-2.0`) and guest (`SEE LICENSE IN THIRD_PARTY.md`) values.
- **`licenses/` and `THIRD_PARTY.md`:** `scripts/licenses.py` writes the bundled licence texts into `licenses/` during the build. `THIRD_PARTY.md` lists and links them.

### Why the platform packages say Apache-2.0

The usual npm practice is to put the package's own licence in the field and keep the licences of bundled code in notice files. That assumes a package that is mainly the publisher's own code with some dependencies bundled in, and it fits these packages:

- They hold the `bocker` binary (Apache-2.0) and youki or vfkit (also Apache-2.0).
- The binary statically links crates under MIT, BSD and other permissive licences. Their texts are in `licenses/` and `THIRD_PARTY.md`.

A strict alternative would be an expression such as `(Apache-2.0 AND MIT AND BSD-3-Clause)`, but common practice does not require it.

### Why the guest image packages say `SEE LICENSE IN THIRD_PARTY.md`

A guest image package is a small Linux distribution, mostly other people's code and much of it GPL. `scripts/build-guest.sh` builds it from:

- **Alpine's kernel**, under `GPL-2.0-only`. This is the largest file.
- **Alpine's userland:** BusyBox (GPL-2.0), musl (MIT), OpenSSL and other packages under a mix of licences.
- **Bocker's own parts:** the `bocker` engine, youki, `buildkitd`, `buildctl` and `rootlesskit` (Apache-2.0), and the scripts from `guest/`.

Bocker's own code is a small part of what is inside, so "the package's own licence" would not describe the package. Labelling it `Apache-2.0` would also mislead the tools that read only the field:

- **Scanners would approve it.** A policy that allows only permissive licences would accept a package that ships a GPL kernel.
- **The GPL terms still apply,** including making the source available. The guest packages meet them with the source bundle (`bocker-guest-sources.tar` on the GitHub release) and the written offer in `THIRD_PARTY.md`. The `SEE LICENSE IN` value sends people there.

**Precedent.** npm packages that mainly ship someone else's binary usually label the binary's licence, not the wrapper's. For example, `ffmpeg-static` says `GPL-3.0-or-later`, not MIT.

**Why not an SPDX expression.** An exact expression such as `(Apache-2.0 AND GPL-2.0-only AND MIT AND ...)` would have to list every Alpine package's licence. It would be wrong as soon as the image changed, and an incomplete expression is worse than a pointer to the full list. The guest packages' `LICENSE` file covers Bocker's own packaging only.

**Decision (December 2026):** the guest image packages keep `SEE LICENSE IN THIRD_PARTY.md`. The test "every package is Apache-2.0 and carries the repository LICENSE" in `tests/packages/bocker/platform_packages.cjs` enforces both values.
