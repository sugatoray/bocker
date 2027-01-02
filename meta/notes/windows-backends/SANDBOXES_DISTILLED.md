# Sandboxes for Bocker, distilled

Research notes as of January 1, 2027. This file replaces reading [`sandboxes/SIMON_WILLISON_SANDBOXES.md`](sandboxes/SIMON_WILLISON_SANDBOXES.md) and [`sandboxes/RUST_SANDBOXES.md`](sandboxes/RUST_SANDBOXES.md); those two keep the sources, stars and details.

**Recommendation:** ship `bocker sandbox` first on **microsandbox**, which Bocker can install from npm as it is, and keep it behind Bocker's backend interface. Use **Quicksand's approach** (QEMU with WHPX when the Windows Hypervisor Platform is on, a software CPU otherwise) as the no-admin fallback through Bocker's `qemu` backend. Grow **OpenVMM** into Bocker's own sandbox layer over time, since it is already the `whp` backend of the feasibility study. Don't offer the no-admin process backends (LiteBox, Elfo) as sandboxes for untrusted code, because they don't isolate as a VM does. The reasons are in [Top picks](#top-picks).

**One hard limit:** no hardware-isolated sandbox on Windows avoids the Windows Hypervisor Platform. Without it, only QEMU's software CPU (10 to 50 times slower, by Quicksand's docs) or WebAssembly (unkernel, v86) can sandbox without admin rights.

## Current picks

The set to build with now, chosen on January 1, 2027. It can grow or change later.

| # | Pick | Role | When it runs |
| --- | --- | --- | --- |
| 1 | **microsandbox** | The main sandbox: a microVM per sandbox, installed from npm | The Windows Hypervisor Platform is on, or on macOS and Linux |
| 2 | **Quicksand's approach (QEMU)** | The fallback: the same VM on Bocker's own QEMU npm package, with WHPX when available and a software CPU otherwise (see the decision below) | The hypervisor is off; slow but fully isolated |
| 3 | **Seatbelt (macOS) and Bubblewrap (Linux)** | A light process sandbox, quick to wire up | On macOS and Linux, for trusted work that needs speed more than VM isolation |
| 4 | **smolvm** | The backup microVM | If microsandbox stalls or stops fitting |
| 5 | **OpenVMM** | Parked: a later sandbox layer of Bocker's own | When Bocker needs full control |

## Decision: Bocker ships its own QEMU for the fallback

Decided on January 1, 2027: for the no-admin fallback, Bocker ships its own trimmed QEMU as an npm package, together with a pre-packaged VM image. It models the design on Quicksand but does not depend on it, so that a firewall can't stop the fallback.

What Quicksand reaches, from its packages `quick-sandbox` 0.17 and `quicksand-core` 0.18 (checked in its source):

- **At install, all from PyPI:** `quicksand-qemu` (44 MB), `quicksand-kernel`, `quicksand-net` (4.6 MB) and `quicksand-alpine` (6.6 MB) are ordinary wheels. Nothing comes from GitHub during `pip install`.
- **At run time, an image that isn't installed as a package** is looked up on pypi.org, then on Quicksand's index at `microsoft.github.io/quicksand/simple/`, a GitHub Pages index of GitHub Releases. `QUICKSAND_PYPI_INDEX_URL` can point it at a company mirror.
- **Container images** (OCI references) come from Docker Hub by default, or from registries such as GHCR.
- **If the QEMU wheel is missing,** `quicksand_core/qemu/installer.py` downloads the Windows QEMU installer from `qemu.weilnetz.de`.

Each of these can fail behind a corporate firewall. Bocker avoids them:

- The QEMU backend package carries a trimmed `qemu-system-x86_64` (WHPX and software CPU; 8.5 MB, 3.0 MB gzipped; cross-compiled, not yet run on Windows).
- The VM image comes in its own npm package, as `@bocker/vm-win32-x64` already does, so the first start needs no download.
- QEMU ships as a separate program, with its source offered, because it is GPL-2.0.

## Every sandbox, for Bocker

| Sandbox | Source note | Native Windows, no WSL | Pros for Bocker | Cons for Bocker | Verdict |
| --- | --- | --- | --- | --- | --- |
| microsandbox | Rust | Yes (WHP) | Rust, Apache-2.0, about 9,700 stars, active; microVM per sandbox; secrets never enter the VM; network rules; OCI images | Needs WHP (admin once); a young company's project | **Model, and candidate embedded backend** |
| smolvm | Both | Yes (WHP) | Rust, Apache-2.0, about 7,500 stars; embeddable; checkpoints and branches; fast starts (Simon measured 0.6 to 1.5 s cold, about 50 ms warm) | Needs WHP; reserves each machine's full memory on Windows | **Second candidate backend** |
| Quicksand (Microsoft) | Simon | Yes (WHPX, or software CPU) | Works with no admin rights by falling back to a software CPU; bundles QEMU in a package; offline by default with allow-lists | Python library; QEMU is heavier and GPL-2.0; software CPU is 10 to 50 times slower | **Model for the `qemu` backend and the no-admin fallback** |
| OpenVMM (Microsoft) | Rust | Yes (WHP) | MIT; already the `whp` backend of the feasibility study; user-mode NAT for host-side network rules | Needs WHP; a general VMM, so the sandbox layer is Bocker's to write | **Use as the VM under `bocker sandbox` on Windows** |
| libkrun | Rust | Through the projects that ship it | The engine under microsandbox, smolvm, virtx and BoxLite; Apache-2.0 | Windows support lives in patched builds; upstream status unconfirmed | Fallback VMM |
| virtx | Rust | Yes (WHP, Windows 11) | Installs from npm, like Bocker; readable Windows patches for libkrun | Small project (158 stars) | Reference |
| BoxLite | Rust | No (WSL2) | Apache-2.0, about 2,800 stars | Needs WSL2 on Windows; native WHPX attempts were closed | Reference only |
| crosvm (Google) | Rust | Yes in code (WHPX) | BSD-3-Clause; proven in Android emulators | Built for Chrome's needs, not containers | Watch |
| Hyperlight (Microsoft) | Rust | Yes (WHP) | Very fast micro-VMs | Runs single functions, not containers | Watch |
| LiteBox, Elfo | Rust (feasibility study) | Yes, no hypervisor | No admin rights, near-native speed | Not a security boundary for hostile code | **Not for sandbox mode**; keep as `litebox` and `elfo` backends for trusted work |
| unkernel | Simon | Yes, no hypervisor | No admin, no hypervisor; its own chart shows system calls near native speed | GPL-2.0; young; unchecked whether it runs ordinary x86-64 images | Watch as a no-hypervisor sandbox |
| v86 | Simon | Yes, no hypervisor | Runs anywhere Node.js runs; BSD-2-Clause | Slow; 32-bit x86 only | Last resort |
| Firecracker, Cloud Hypervisor, Kata Containers | Rust | No (Linux only) | Proven, fast | Not on Windows | Only inside Bocker's Linux engine |
| Seatbelt, Bubblewrap, Anthropic `srt` | Simon | No | Very fast process sandboxes on macOS and Linux | No Windows; weaker than a VM | Optional light mode on macOS and Linux |
| gVisor | Simon | No | User-space kernel, strong isolation | Linux only | Design model for the no-admin engine |
| Apple Containers | Simon | No | Lightweight VMs | macOS only | None for Windows |
| HCS (Claude Cowork) | Simon | Yes | Native Hyper-V VMs | Admin rights for each VM's lifecycle | Not for the no-admin goal |
| Fly Sprites, Deno Sandbox, Modal, E2B | Both | Over the network | No local setup at all | Cloud accounts, cost, files leave the machine | Models for the `remote` backend |
| Monty, MicroPython in WebAssembly, Pyodide, JavaScript sandboxes | Both | Yes | Tiny and fast | One language only | Not for Bocker |

## Comparison for Bocker

How each option would serve `bocker sandbox` on Windows, judged against the feasibility study. Sizes are the unpacked Windows x64 package on npm, or the download a project's own docs give; npm figures were read from the npm registry on January 1, 2027. Speeds are each project's own claims unless marked.

| Option | Hypervisor | Fits the study | Easy to use today | Work to integrate | Upkeep for Bocker | Safety | First version | Features | Speed | Windows download | Install from a registry |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| **microsandbox** | WHP (admin once) | High | High: `npm i -g microsandbox`, CLI and SDK | Low: drive its CLI or SDK | Low; depends on a young company | Strong: VM per sandbox, secrets stay on the host, network rules | **Days to weeks** | High: OCI images, secrets, network policy, metrics | Boots in under 100 ms (its claim) | About 122 MB | **Yes: npm**, with a package per platform, like Bocker's |
| **smolvm** | WHP | High | High: `smolvm.exe` | Medium: CLI or Rust library | Low to medium | Strong: VM per workload | Weeks | High: OCI images, checkpoints, branches | 0.6 to 1.5 s cold, about 50 ms warm (Simon Willison) | Not checked | No: a GitHub release zip |
| **virtx** | WHP, Windows 11 only | Medium | Medium | Medium | Medium to high: small project | Strong: VM per sandbox | Weeks | Medium | Not measured | About 13 MB | Yes: npm `@brekkylab/virtx` |
| **Quicksand's approach** (Microsoft, QEMU) | **None needed:** WHPX if on, else software CPU | High, as the no-admin fallback | Medium: a Python library | Medium to high: Bocker reuses the QEMU approach, not the Python code | Medium: QEMU is large but stable | Strong: a full VM, even on the software CPU | Weeks | High: offline by default, allow-lists, snapshots | Near native with WHPX; 10 to 50 times slower without (its docs) | Quicksand's QEMU 44 MB (its docs); a trimmed Bocker build of `qemu-system-x86_64` (WHPX and software CPU) measured 8.5 MB, 3.0 MB gzipped, cross-compiled but not yet run on Windows | PyPI only; Bocker would ship QEMU in its own package |
| **OpenVMM, with Bocker's own sandbox layer** (Microsoft) | WHP | **Highest:** the study's `whp` backend | Low: a VMM with no sandbox features | High: proxy, secrets and lifecycle are Bocker's to write | Medium: Microsoft maintains the VMM; its CLI may change | Strong: VM | Months | Low today, grows with Bocker | Near native | Not checked (one exe) | No: Bocker builds and ships it |
| BoxLite | WSL2 on Windows | Low: misses the no-WSL goal | High on macOS and Linux | Low | Low | Strong: VM | Weeks, not on Windows | High | Fast | No Windows package | npm, macOS and Linux only |
| LiteBox, Elfo | None | High for trusted work only | Low: early | High | Medium | **Weak:** not a boundary for hostile code | Months | Partial Linux support | Near native | Not checked | No |
| unkernel | None (WebAssembly) | Low to medium | Medium | Medium | Medium; GPL-2.0 | WebAssembly isolation | Weeks | Unchecked for ordinary images | Near-native system calls (its chart) | About 18 MB | Yes: npm `unkernel` |
| v86 | None (emulator) | Low | Medium | Medium | Low | Emulator isolation | Weeks | 32-bit x86 only | Slow | About 20 MB | Yes: npm `v86` |
| Hyperlight (Microsoft) | WHP | Low: runs functions, not containers | Low | High | Medium | Strong | Months | Low for containers | Very fast | Not checked | crates.io (Rust) |
| Seatbelt, Bubblewrap, Anthropic `srt` | None; macOS and Linux only | None on Windows | High | Low | Low | Process sandbox, weaker than a VM | Days | Medium | Native | `srt` about 12 MB | npm `@anthropic-ai/sandbox-runtime`, no Windows |
| Firecracker, Cloud Hypervisor, Kata, gVisor | Linux only | None on Windows | n/a | n/a | n/a | Strong | n/a | High on Linux | Fast | n/a | n/a |
| Cloud: Fly Sprites, E2B, Deno Sandbox, Modal | None locally | The `remote` backend | High | Low | Low; depends on a vendor | The vendor's | Days | High | Network-bound | None | SDKs on npm |

## Top picks

1. **microsandbox, for the first version.** It is the quickest way to a working `bocker sandbox` on Windows, macOS and Linux.
    - It installs from npm with a package per platform, the same pattern Bocker uses, so Bocker can install it rather than ship its own VMM.
    - Secrets, network rules and OCI images already work, so Bocker writes only the command and the glue.
    - Costs: the Windows Hypervisor Platform must be on (one admin step), the Windows package is about 122 MB, and it ties Bocker to a young project. Keep it behind the backend interface and pin its version.
2. **Quicksand's approach, QEMU, for the no-admin fallback.** It is the only option with real VM isolation that works when the hypervisor is off.
    - Bocker's `qemu` backend would follow it: WHPX when available, the software CPU otherwise, offline by default with allow-lists.
    - Costs: QEMU is GPL-2.0 (ship it as a separate program, with its source), and it is 10 to 50 times slower without WHPX. Quicksand's QEMU is 44 MB, but a trimmed Bocker build measured 8.5 MB (3.0 MB gzipped); that build is cross-compiled and not yet run on Windows.
3. **OpenVMM, for Bocker's own sandbox layer later.** It gives the most control and the least outside dependence.
    - It is MIT, maintained by Microsoft, and the same VM as the study's `whp` backend, so sandboxes and `bocker machine` share one code path.
    - Costs: months of work for the proxy, secrets and lifecycle that microsandbox already has.

smolvm is the runner-up to microsandbox: equally capable, but not installable from npm today.

## `bocker sandbox`, in short

A sandbox is a disposable VM with its own Bocker engine, for running an agent or untrusted code, in the spirit of Docker's sandbox command.

1. **One microVM per sandbox** on the chosen VM backend: `whp` (OpenVMM) by default on Windows, `qemu` where WHP is off (slow, no admin), `vfkit` on macOS, KVM on Linux. WSL can't give each sandbox its own VM, because every WSL distribution shares one. An embedded microsandbox backend is the alternative to writing this layer.
2. **Its own engine:** the sandbox boots the same VM image as `bocker machine`, so `bocker run` and `bocker build` inside it can't reach the host's containers or images.
3. **The workspace:** only the folder named on the command line is shared in, over virtio-fs, read-write or read-only.
4. **Network off by default:** all traffic goes through Bocker's user-mode network stack on the host, which applies a domain allow-list, as Quicksand and microsandbox do. No admin rights are needed.
5. **Credentials stay on the host:** the sandbox sees placeholders, and the host proxy swaps in the real secret on allowed outgoing requests, as microsandbox and Simon Willison's external sandboxes do.
6. **Reset and snapshot:** throw the sandbox away, or save and revert it, as smolvm and Quicksand allow.

Example: `bocker sandbox run --workspace . --allow api.github.com --secret GITHUB_TOKEN -- claude`.

## What this changes in the plans

- Sandbox mode reuses the `whp` and `qemu` VM backends from [`FEASIBILITY_STUDY.md`](FEASIBILITY_STUDY.md), so it comes after phases 1 and 2 there.
- The host-side network stack and proxy are new work, shared by every VM backend.
- The process backends (`litebox`, `elfo`) stay for trusted work and are refused by `bocker sandbox`, with a message that says why.
