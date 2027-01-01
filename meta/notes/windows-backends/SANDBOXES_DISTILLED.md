# Sandboxes for Bocker, distilled

Research notes as of January 1, 2027. This file replaces reading [`sandboxes/SIMON_WILLISON_SANDBOXES.md`](sandboxes/SIMON_WILLISON_SANDBOXES.md) and [`sandboxes/RUST_SANDBOXES.md`](sandboxes/RUST_SANDBOXES.md); those two keep the sources, stars and details.

**Recommendation:** build `bocker sandbox` on the same VM backends as the rest of Bocker on Windows, one microVM per sandbox, and follow microsandbox's design, which is the best fit found: Rust, Apache-2.0, native on Windows through the Windows Hypervisor Platform, with host-held secrets and network rules. Use Quicksand's approach (QEMU, WHPX when available, software CPU otherwise) as the no-admin fallback. Don't offer the no-admin process backends (LiteBox, Elfo) as sandboxes for untrusted code, because they don't isolate as a VM does.

**One hard limit:** no hardware-isolated sandbox on Windows avoids the Windows Hypervisor Platform. Without it, only QEMU's software CPU (10 to 50 times slower, by Quicksand's docs) or WebAssembly (unkernel, v86) can sandbox without admin rights.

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
