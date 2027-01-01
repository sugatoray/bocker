# Rust sandboxes and VMMs

Research notes as of January 1, 2027. Stars and last push are as GitHub's search API showed them that day. Claims about speed and platform support are each project's own unless the note says otherwise.

Three Rust sandboxes already run natively on Windows without WSL: **microsandbox**, **smolvm** and **virtx**. All three put each sandbox in its own microVM on libkrun and need the Windows Hypervisor Platform (one admin step to enable). microsandbox is the best fit for a `bocker sandbox` command: Apache-2.0, about 9,700 stars, active today, and it already keeps secrets out of the VM and enforces network rules. BoxLite, Firecracker, Cloud Hypervisor and Kata Containers don't run natively on Windows.

See [`../SANDBOXES_DISTILLED.md`](../SANDBOXES_DISTILLED.md) for the combined view and the recommendation, and [`SIMON_WILLISON_SANDBOXES.md`](SIMON_WILLISON_SANDBOXES.md) for the sandboxes from Simon Willison's posts.

## The sandboxes

| Project | Stars, last push | Licence | How it isolates | Hosts | Native Windows, no WSL | For Bocker |
| --- | --- | --- | --- | --- | --- | --- |
| [microsandbox](https://github.com/superradcompany/microsandbox) | 9,694, Jan 1, 2027 | Apache-2.0 | A microVM per sandbox on libkrun, with smoltcp networking; OCI images; also a hosted cloud | macOS, Linux (KVM), Windows (WHP) | **Yes.** Its README asks only for WHP on Windows, and its source has Windows-specific code (for example a Windows file-sharing backend). Checked in its repository, which confirms the earlier claim | **Best fit for `bocker sandbox`:** secrets that never enter the VM, per-sandbox network rules, metrics. Use it as the reference design, or as an embedded sandbox backend |
| [smolvm](https://github.com/smol-machines/smolvm) | 7,544, Jan 1, 2027 | Apache-2.0 | A microVM per workload on libkrun, with its own guest kernel; OCI images | macOS, Linux (KVM), Windows x64 (WHP) | **Yes**, `smolvm.exe` with WHP on. On Windows a running machine reserves its full memory against the commit limit | Embeddable library, checkpoints, branches; a second candidate backend |
| [virtx](https://github.com/brekkylab/virtx) | 158, Jan 1, 2027 | Apache-2.0 | A microVM per sandbox on a patched libkrun | macOS (Apple silicon), Linux, Windows 11 x64 (WHP) | **Yes** | Installs from npm and pip, the same delivery as Bocker; its libkrun patches for Windows are worth reading |
| [BoxLite](https://github.com/boxlite-ai/boxlite) | 2,817, Jan 1, 2027 | Apache-2.0 | A microVM per box on libkrun | macOS, Linux, Windows **through WSL2** | **No.** Its README lists Windows as WSL2 with KVM; two pull requests for native WHPX (#450 and #476) were closed without merging. Confirms the earlier claim | Design reference only for Windows |
| [libkrun](https://github.com/libkrun/libkrun) | 3,127, Dec 21, 2026 | Apache-2.0 | A VMM library: the guest kernel and VM in the caller's own process | macOS, Linux; a Windows WHPX backend was described in March 2026 | Through the projects above, which ship Windows builds; I didn't confirm how much is in upstream | The engine under microsandbox, smolvm, virtx and BoxLite, and the fallback VMM in the feasibility study |
| [OpenVMM](https://github.com/microsoft/openvmm) (Microsoft) | 2,021, Dec 28, 2026 | MIT | A general VMM: Linux direct boot, virtio-fs, vsock, user-mode NAT | Windows (WHP), Linux (KVM, MSHV), macOS | **Yes**, WHP | The `whp` backend in [`../FEASIBILITY_STUDY.md`](../FEASIBILITY_STUDY.md); can run one VM per sandbox too |
| [crosvm](https://github.com/google/crosvm) (Google) | 1,404 (mirror), Dec 30, 2026 | BSD-3-Clause | ChromeOS's VMM, with a WHPX backend in its source | Linux, ChromeOS, Windows (WHPX) | Yes in code; an Android emulator ([EasyDroid](https://github.com/Windy-Studio-Dev/EasyDroid)) uses it on WHPX | Possible VMM, but tuned for Chrome's needs |
| [Hyperlight](https://github.com/hyperlight-dev/hyperlight) (Microsoft) | 4,891, Jan 1, 2027 | Apache-2.0 | Tiny micro-VMs that run one function inside an app, with no OS; `hyperlight-unikraft` runs Linux programs in them | Windows (WHP), Linux (KVM, MSHV) | **Yes** | Not a container sandbox today; worth watching for very fast one-shot runs |
| [LiteBox](https://github.com/microsoft/litebox) (Microsoft) | 3,420, Jan 1, 2027 | MIT | A library OS: Linux programs without a VM | Windows, Linux | **Yes**, no hypervisor, no admin | The `litebox` backend in the feasibility study. Not a security boundary for hostile code, so not for sandbox mode |
| [Firecracker](https://github.com/firecracker-microvm/firecracker) (Amazon) | 38,866, Dec 28, 2026 | Apache-2.0 | Minimal microVMs on KVM | Linux only | No | Proven design for fast starts and small devices; usable only inside Bocker's Linux engine |
| [Cloud Hypervisor](https://github.com/cloud-hypervisor/cloud-hypervisor) | 6,719, Jan 1, 2027 | Apache-2.0 or BSD-3-Clause | VMM for cloud workloads | Linux (KVM, MSHV) | No | Same as Firecracker |
| [Kata Containers](https://github.com/kata-containers/kata-containers) | 9,422, Dec 31, 2026 | Apache-2.0 | A VM per container under a container runtime (Rust runtime) | Linux | No | Model for "each container its own VM" inside the Linux engine |
| Monty (Pydantic) | not checked | MIT | A sandboxed subset of Python written in Rust | Anywhere | Yes | No: one language only |
| [sandbox-runtime-rs](https://github.com/KonghaYao/sandbox-runtime-rs) | 18, Dec 2, 2026 | Apache-2.0 | A Rust port of Anthropic's `srt` (Seatbelt and Bubblewrap) | macOS, Linux; lists a Windows build whose runtime it calls unverified | Unproven | Reference only |

Not Rust but often compared: [E2B](https://github.com/e2b-dev/E2B) (15,462 stars, Apache-2.0), cloud sandboxes on Firecracker; a model for the `remote` backend.

## What carries over to Bocker

- **libkrun is the common engine** of the Rust sandboxes that run on Windows, and OpenVMM is the one Microsoft maintains. Either can give each sandbox its own VM on WHP.
- **microsandbox's secrets design:** the real key stays on the host, the VM sees a placeholder, and the host swaps it in on outgoing requests. The same pattern appears in Simon Willison's external sandboxes.
- **Network rules on the host side:** a user-mode network stack (smoltcp in microsandbox, Consomme in OpenVMM) means every packet passes through code that Bocker controls, so allow-lists need no admin rights.
- **No Rust sandbox gives VM isolation on Windows without WHP.** Every hardware-isolated option needs the feature on; only emulation (QEMU's software CPU) or WebAssembly (unkernel) avoids it.
