# License

Bocker is licensed under [Apache-2.0](../../../../../LICENSE); the programs its packages bundle keep their own licenses, listed below.

## Bocker

| Part | License | Declared in |
| --- | --- | --- |
| The launcher, `@sugatoray-ai/bocker` | [Apache-2.0](../../../../../LICENSE) | `src/packages/bocker/package.json` |
| The native packages, `@bocker/linux-*`, `@bocker/darwin-*`, `@bocker/win32-*` | Apache-2.0 | each package's `package.json` |
| The BuildKit packages, `@bocker/buildkit` and `@bocker/buildkit-linux-*` | Apache-2.0 | each package's `package.json` |
| The VM image packages, `@bocker/vm-*` | `SEE LICENSE IN THIRD_PARTY.md` | each package's `package.json` |

## Bundled programs

| Program | Version | License | In | Declared in |
| --- | --- | --- | --- | --- |
| youki (patched by Bocker) | 0.8.0 | Apache-2.0 | Linux packages, VM image | `youki-LICENSE` in the package |
| libseccomp (linked into youki) | 2.6.2 | LGPL-2.1 | Linux packages, VM image | `licenses/youki/` in the package |
| vfkit | 0.6.4 | Apache-2.0 | macOS packages | `vfkit-LICENSE` in the package |
| BuildKit `buildkitd` | 0.35.2 | Apache-2.0 | BuildKit packages, VM image | the package's `THIRD_PARTY.md` |
| RootlessKit | 2.3.6 | Apache-2.0 | BuildKit packages, VM image | the package's `THIRD_PARTY.md` |
| xterm.js (`@xterm/xterm`, `@xterm/addon-fit`) | 6.0.0, 0.11.0 | MIT | `bocker ui` | [`THIRD_PARTY.md`](../../THIRD_PARTY.md#browser-interface) |
| Alpine Linux 3.22 packages, including the Linux kernel and BusyBox | see `guest/alpine-*.lock` | GPL-2.0, MIT, BSD-3-Clause and others, each its own | VM image | the VM image's package database |
| Rust crates compiled into `bocker` | see `Cargo.lock` | Each crate's own, mostly MIT or Apache-2.0 | every native package | `licenses/bocker/` in the package |

The versions are those pinned for Bocker 0.36.0 in [`scripts/buildkit.pins`](../../scripts/buildkit.pins), [`scripts/vfkit.pins`](../../scripts/vfkit.pins) and the youki build script. [`THIRD_PARTY.md`](../../THIRD_PARTY.md) has the full notices, the sources, and how to rebuild youki with a changed libseccomp.

## What this means

- Using Bocker, or changing and sharing its code → Apache-2.0.
- Sharing a native package → also the licenses of the programs it bundles, whose texts are in its `licenses/` folder.
- Sharing the VM image → also the licenses of its Alpine packages, whose sources are in each VM image release's `bocker-vm-sources.tar`.

See also: [`THIRD_PARTY.md`](../../THIRD_PARTY.md) · [Why Bocker](getting-started/why-bocker.md)
