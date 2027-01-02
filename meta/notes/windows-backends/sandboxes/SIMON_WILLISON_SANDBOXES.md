# Sandboxes from Simon Willison's posts

Research notes as of January 1, 2027. Stars and last push are as GitHub's search API showed them that day. Claims about speed and platform support are each project's own unless the note says otherwise.

Two of the sandboxes in [Simon Willison's sandboxing posts](https://simonwillison.net/tags/sandboxing/) run natively on Windows without WSL and could serve Bocker: Microsoft's **Quicksand** (QEMU with WHPX, falling back to a software CPU, no admin rights) and **smolvm** (libkrun microVMs on the Windows Hypervisor Platform). **unkernel** and **v86** run anywhere Node.js runs, with no hypervisor at all, but they are slow or limited. The rest are macOS-only, Linux-only, cloud services, or single-language sandboxes.

See [`SANDBOXES_DISTILLED.md`](../SANDBOXES_DISTILLED.md) for the combined view and the recommendation, and [`RUST_SANDBOXES.md`](RUST_SANDBOXES.md) for the sandboxes beyond these posts.

## Posts read

- [External sandboxes for coding agents](https://simonwillison.net/2026/Nov/17/external-sandboxes-for-coding-agents/) (Nov 17, 2026): three sandboxes behind one localhost API, built on v86, Apple Containers and Quicksand, each with an optional HTTP(S) allow-list proxy and a credential replacement mechanism, so the agent never sees the secret.
- [smolmachines / smolvm as a sandbox for untrusted Python and JavaScript](https://simonwillison.net/2026/Aug/19/smolmachines-untrusted-sandbox/) (Aug 19, 2026): cold starts of about 0.6 to 1.5 seconds and warm runs of about 50 ms; needs KVM on Linux.
- [How we contain Claude across products](https://simonwillison.net/2026/May/30/how-we-contain-claude/) (May 30, 2026): gVisor for Claude.ai, Seatbelt and Bubblewrap for Claude Code on macOS and Linux, and full VMs for Claude Cowork (Apple's Virtualization framework on macOS, HCS on Windows).
- The [sandboxing tag](https://simonwillison.net/tags/sandboxing/), page 1: unkernel (Dec 31, 2026), Fly Sprites (Dec 15, 2026), Deno (Oct 9, 2026), MicroPython in WebAssembly (June 2026), Monty (May 22, 2026), JavaScript sandboxing research (Mar 22, 2026), Deno Sandbox (Feb 3, 2026).

## The sandboxes

| Sandbox | Stars, last push | Licence | How it isolates | Hosts | Native Windows, no WSL | For Bocker |
| --- | --- | --- | --- | --- | --- | --- |
| [Quicksand](https://github.com/microsoft/quicksand) (Microsoft) | 464, Dec 29, 2026 | MIT | A full Linux VM in a bundled QEMU; boots Docker or OCI images | macOS arm64, Linux x64 and arm64, Windows x64 and arm64 | **Yes.** WHPX when the Windows Hypervisor Platform is on, else QEMU's software CPU (its docs: 10 to 50 times slower); no admin rights | **Borrow for the `qemu` backend:** how it bundles QEMU in a package, its WHPX flags (`-accel whpx,kernel-irqchip=off`), and its network policy (offline by default, domain allow-lists). A Python library, so Bocker borrows the design rather than embedding it |
| [smolvm](https://github.com/smol-machines/smolvm) (smol machines) | 7,544, Jan 1, 2027 | Apache-2.0 | A microVM per workload on libkrun; OCI images | macOS (Hypervisor.framework), Linux (KVM), Windows x64 (WHP) | **Yes**, with the Windows Hypervisor Platform on; ships `smolvm.exe` | **Strong model for `bocker sandbox`:** Rust, embeddable, one VM per sandbox, checkpoints and branches. Needs WHP, so one admin step |
| [unkernel](https://github.com/pithings/unkernel) | 8,165, Jan 1, 2027 | GPL-2.0 | A real Linux kernel compiled to WebAssembly; `unkernel-rs` runs it under Wasmtime | Anywhere Node.js, a browser or Wasmtime runs | **Yes**, with no hypervisor and no admin | A no-hypervisor sandbox to watch. Its own chart puts system calls near native speed; I didn't check whether it runs ordinary x86-64 images or only programs built for it. GPL-2.0, so run it as a separate program |
| [v86](https://github.com/copy/v86) | 23,910, Dec 29, 2026 | BSD-2-Clause | Emulates a whole 32-bit x86 PC, with a JIT to WebAssembly | Browser or Node.js | **Yes**, with no hypervisor | Last resort only: slow, and it can't run x86-64 images |
| Apple Containers | not checked | Apache-2.0 | A lightweight VM per container | macOS on Apple silicon | No | None for Windows |
| Seatbelt | part of macOS | Apple's | macOS's process sandbox profiles | macOS | No | A fast light mode on macOS, not a VM boundary |
| [Bubblewrap](https://github.com/containers/bubblewrap) | 10,194, Nov 25, 2026 | LGPL | Unprivileged Linux namespaces | Linux | No | A fast light mode on Linux, where Bocker already uses namespaces |
| Anthropic Sandbox Runtime (`srt`) | not checked | Apache-2.0 | Wraps Seatbelt and Bubblewrap, with a network proxy | macOS, Linux | No (a community Rust port lists a Windows build whose runtime it calls unverified) | Reference for the network proxy and allow-list design |
| gVisor (Google) | not checked | Apache-2.0 | A user-space Linux kernel that answers system calls | Linux | No | The design model for the no-admin engine in [`FEASIBILITY_STUDY.md`](../FEASIBILITY_STUDY.md); not usable on Windows |
| Fly Sprites | [Go SDK](https://github.com/superfly/sprites-go): 33, Dec 28, 2026 | Apache-2.0 (SDK) | Persistent cloud VMs | Fly.io's cloud | Reached over the network | A model for the `remote` backend |
| Deno Sandbox, Modal | not checked | Services | Cloud sandboxes | Their clouds | Over the network | Same as Fly Sprites |
| HCS (Claude Cowork on Windows) | part of Windows | Microsoft's | Hyper-V VMs through the Host Compute Service | Windows | Yes, but needs admin rights for each VM's lifecycle, as the feasibility study found | Not for Bocker's no-admin goal |
| Monty, MicroPython in WebAssembly, Pyodide, JavaScript sandboxes (isolated-vm, QuickJS and others) | not checked | Various | Sandbox one language's code | Anywhere | Yes | No: they run snippets of one language, not Linux programs or containers |

## What carries over to Bocker

- **The external sandbox pattern:** the agent stays outside and sends work over a local API, which is what Bocker's bridge already is.
- **A host-side proxy with an allow-list and credential replacement:** every one of Simon's external sandboxes has it, and Quicksand starts offline by default. Bocker's sandbox mode should do the same.
- **Bundling the VM runtime in the package:** Quicksand ships QEMU and a kernel inside a Python package with no WSL or admin rights, the same shape as shipping a backend in an npm package.
