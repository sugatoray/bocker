# Bocker on Windows without WSL: feasibility

Research notes as of January 1, 2027. Project states, star counts and benchmark figures are as their sources showed them that day.

## Verdict: doable, with one condition

Yes. `npm install --global @sugatoray-ai/bocker` can set up and run Bocker’s Linux VM on Windows 11, and on Windows 10 version 2004 or later, with no WSL at all. The VM runs on the Windows Hypervisor Platform (WHP) through Microsoft’s open-source Rust VMM, [OpenVMM](https://github.com/microsoft/openvmm), as a normal user process, the way vfkit runs Bocker’s VM on macOS today.

The one condition: hardware virtualization must be on, and the Windows optional feature “Windows Hypervisor Platform” must be enabled once by an administrator (one command and usually a restart). After that, installing, downloading the VM image, starting it, running containers and opening shells all work as a standard user. Nothing uses `wsl.exe`, a WSL distribution, the Microsoft Store or WSL’s Group Policy and Intune settings.

A version with no admin rights and no Windows features at all is also feasible, and less far-fetched than it sounds: three projects already run Linux containers on Windows as a normal user with no VM, at close to Docker Desktop’s speed for most work (silobox, Elfo and Microsoft’s LiteBox). They run the program’s code directly on the CPU and answer its Linux system calls themselves. For Bocker this is the biggest job in the study, a new Windows engine rather than a new driver, but MIT-licensed building blocks exist. Where even that can’t run a program, full CPU emulation of Bocker’s VM image needs no admin either, just slowly.

- **Best case (WHP already enabled by IT or by another tool):** a true one-command install.
- **Usual case:** one admin step once, then WSL-free forever.
- **Locked-down case:** the no-admin engine runs most containers; emulation or a remote engine covers the rest.

Others have started down this road: about a dozen GitHub projects run Linux on Windows without WSL, none of them mature yet (see Existing WSL-like projects on GitHub).

## What Bocker needs from a Linux VM today

Bocker already has everything a WSL-free Windows path needs except the VMM itself. The macOS vfkit driver is the template: a third driver beside `vfkit` and `wsl` would boot the same image the same way.

What the guest expects, from [desktop-platforms.md](https://github.com/sugatoray/bocker/blob/main/docs/design/desktop-platforms.md):

- **Boot:** a direct Linux boot of Alpine’s `linux-virt` kernel (6.12) plus `initramfs.gz`, with a kernel command line (`console=hvc0 quiet panic=-1 bocker.share=TAG:PATH`). No bootloader, no disk image to install.
- **Storage:** one virtio block disk for Bocker’s data, formatted ext4 on first boot (a sparse raw `data.img`, 64 GiB by default).
- **Host folders:** virtiofs shares mounted at `bocker.share` paths. The bridge already rewrites Windows drive paths through `BOCKER_SHARES`.
- **Control channel:** the guest agent listens on vsock port 1024; the Engine API and BuildKit on vsock 2375 and 2376. vfkit exposes these as host Unix sockets.
- **Network:** a NIC that gets an address by DHCP, with NAT to the outside.
- **Shutdown:** the agent’s `PowerOff`, so the VMM only has to notice that the guest powered off.
- **Ports:** the macOS forwarder (`bocker internal-port-forwarder`) already mirrors guest listening ports over the agent, with TCP and UDP. It is host-neutral and can serve Windows unchanged.

What changes on Windows:

- The Windows client refuses `unix://` and `vsock://` addresses today; it reaches the VM only through `wsl://`. A new `whp://` (or named-pipe) transport is needed. Windows has had `AF_UNIX` sockets since Windows 10 1803, and named pipes are already used for the Engine API.
- `BOCKER_MACHINE_DRIVER` accepts only `vfkit` and `wsl`. A third value, with Windows defaulting to it when WSL is absent, is the only change to the machine layer’s shape.
- The Windows npm package (`@bocker/win32-x64`) carries only `bocker.exe`; it would also carry the VMM binary, as the macOS packages carry vfkit.

## The hypervisor project seen on X

I could not pin down the exact post. No hypervisor written in the Blood language turned up; Blood is a new AI-oriented language with no VMM project I could find, so the project was most likely in Rust. Several Rust projects that run Linux on WHP appeared in late 2026, and the two most likely matches are Rux (newest, and described exactly as a WSL-free Linux runtime) and OpenVMM (the most capable). Confidence that it is one of the rows below: medium.

| Project | What it is | State (as of Jan 1, 2027) | License | Use for Bocker |
| --- | --- | --- | --- | --- |
| [Rux](https://github.com/repo-tech/rux) | Rust Linux runtime for Windows on WHP and HCS, “not WSL”; repo created Dec 27, 2026 | No Linux boot verified yet | Apache-2.0 | Idea match, too early to build on |
| [OpenVMM](https://github.com/microsoft/openvmm) | Microsoft’s Rust VMM (the Hyper-V team’s); one `openvmm.exe`; WHP on Windows, KVM on Linux | Releases up to v0.6.0; Linux direct boot, virtio-fs, virtio-vsock, user-mode NAT | MIT | **Recommended VMM** |
| [Spark in Jerboa](https://github.com/JerboaVM/jerboa/pull/392) | Rust VMM on WHP; Jerboa dropped WSL2 on Windows with it on Dec 8, 2026 | Merged; runs as a standard user once WHP is on; boots only Jerboa’s own Rust kernel | Apache-2.0 | Proof the approach works; not reusable |
| [vmmc](https://github.com/dnz-c/vmmc) | Rust desktop hypervisor on WHP, VMware-style app | Linux boots in about 0.3 s; direct Linux boot, virtio-blk, virtio-net | Apache-2.0 | Alternative VMM, desktop-focused |
| [RQEM](https://github.com/jojin1709/rqem) | Pure-Rust QEMU-like VMM for Windows on WHPX, with a software CPU fallback | Early, GUI-centered | GPL-2.0 | Possible emulation tier |
| [libkrun on WHPX](https://a3s-lab.github.io/a3s/blog/en/libkrun-libkrunfw-whpx) | Windows backend for libkrun (Podman’s microVM library) | Boots Linux 5.10; single vCPU; virtio-fs, vsock, net work | Apache-2.0 | Fallback VMM if OpenVMM falls short |
| [silobox](https://github.com/Joel21/silobox) | Rust container tool that serves Linux system calls itself, with no VM | Runs Alpine, nginx, Postgres on Windows without admin | GPL-3.0 | Frontier idea; a different engine, not a VM |

Two projects in the next section are also candidates: virtx, and IronHypervisor, whose pull request adding Windows machines without WSL merged on Dec 23, 2026. If you can find the post, send me the name and I’ll check it against this design.

## Existing WSL-like projects on GitHub

About a dozen GitHub projects already run Linux on Windows without WSL, but none is a mature WSL replacement: most are weeks or months old, from one person, with under 200 stars. OpenVMM is the one large, maintained engine, and it is an engine, not a product. The closest to Bocker’s goal are virtx, which installs from npm and runs libkrun on WHP, and Solon, a Docker replacement with its own small Hyper-V VM.

Stars and last push as GitHub’s search API showed them on Jan 1, 2027.

| Project | Stars, last push | License | What Windows needs | How it works | For Bocker |
| --- | --- | --- | --- | --- | --- |
| [OpenVMM](https://github.com/microsoft/openvmm) | 2,021, Dec 28, 2026 | MIT | WHP feature | Microsoft’s Rust VMM; one exe; virtio-fs, vsock, user-mode NAT | **Build on it** (recommended VMM) |
| [virtx](https://github.com/brekkylab/virtx) | 158, Jan 1, 2027 | Apache-2.0 | Windows 11 x64, WHP feature (admin once) | Rust sandbox tool on a patched libkrun; installs with `npm install @brekkylab/virtx` or pip | **Borrow:** the same npm-delivered, WSL-free VM model; its libkrun-on-Windows patches are the fallback VMM path |
| [Solon](https://github.com/v94lere/solon) | 22, Nov 29, 2026 | Apache-2.0 | Windows 10 22H2 or 11, Home too; Hyper-V or Virtual Machine Platform; installer elevates once and adds a Windows service | Docker engine in its own tiny VM, talked to through a local pipe; custom file sharing it says is 3.6 to 94 times faster than 9P | **Borrow ideas:** the one-time service that removes later admin prompts, and its file sharing. Closest competitor to Bocker on Windows |
| [IronHypervisor](https://github.com/nervosys/IronHypervisor) | 110, Dec 28, 2026 | AGPL-3.0 | WHP feature | Rust type-2 hypervisor (KVM, WHPX, HVF) aimed at AI agents; PR #339, merged Dec 23, 2026, added machines on Windows without WSL | Read for ideas only: AGPL code can’t go into Apache-2.0 Bocker |
| [MyVM](https://github.com/Kalisala/myvm) | 0, Dec 21, 2026 | Apache-2.0 | WHP feature; MSI installer | Rust VMM; one click sets up Alpine with `dockerd` and forwards ports to `localhost` | Same pattern as Bocker’s, very new; a reference, not a base |
| [WINQ-EMU](https://github.com/cmspam/winq-emu) | 54, Sep 28, 2026 | None on the launcher; its QEMU fork is GPL | WHP feature | QEMU fork tuned for WHPX, with host-CPU passthrough and Vulkan GPU, for Linux desktops | Its WHPX patches could help a QEMU tier |
| [Hyperlight](https://github.com/hyperlight-dev/hyperlight) | 4,891, Jan 1, 2027 | Apache-2.0 | WHP | Microsoft’s micro-VMs for running single functions inside an app, not a Linux system | Not WSL-like; no |
| [LiteBox](https://github.com/microsoft/litebox) | 3,420, Jan 1, 2027 | MIT | Nothing | Library OS that runs Linux programs without a VM | Build on it for the no-admin path |
| [silobox](https://github.com/Joel21/silobox) | not shown by search | GPL-3.0 | Nothing for Linux images; WHP for its VM mode | Serves Linux system calls itself, no VM | Proof the no-admin path works; GPL-3.0, ideas only |
| [Open VM Lite](https://github.com/hdsme/open-vm-lite) | 0, Dec 21, 2026 | None found | Virtual Machine Platform; elevated PowerShell for each start | HCS and HCN Debian VM reached by SSH | Shows HCS needs admin per start; no license, so no reuse |
| [Rux](https://github.com/repo-tech/rux) | 0, Jan 1, 2027 | Apache-2.0 | WHP or HCS; admin may be needed | WSL-free Linux runtime in Rust | No Linux boot yet; too early |
| [RQEM](https://github.com/jojin1709/rqem) | 2, Dec 21, 2026 | GPL-2.0 | WHP, or none with its software CPU | Pure-Rust QEMU-like VMM with a GUI | A possible emulation tier; GPL |

No Zig hypervisor for Windows turned up: the Zig projects found, such as [zvisor](https://github.com/b0bleet/zvisor) (148 stars), run only on Linux KVM. Tools like [winix](https://github.com/0xsambit/winix) translate Linux commands to Windows and are not Linux at all.

## Routes surveyed

WHP driven from a user-mode VMM is the only route that is fast, needs no admin rights at run time and avoids WSL. Every hardware-accelerated route needs one Windows optional feature; only emulation needs none.

| Route | Windows feature needed | Admin rights | Speed | Fit for Bocker |
| --- | --- | --- | --- | --- |
| **OpenVMM on WHP** | Windows Hypervisor Platform | Once, to enable the feature | Near native CPU; device I/O in user mode | **Best.** vfkit’s twin: direct kernel boot, virtio-fs, vsock exposed as a host socket, user-mode NAT |
| Own Rust VMM on WHP | Windows Hypervisor Platform | Once | Same as above | Possible (Spark, vmmc, libkrun show it), but months of device work OpenVMM already has |
| QEMU with WHPX | Windows Hypervisor Platform | Once | Good; QEMU tests x64 from Windows 10 2004 | Works today; heavier, GPL-2.0, C dependencies |
| HCS (Host Compute Service), as WSL2 and [Open VM Lite](https://github.com/hdsme/open-vm-lite) use | Virtual Machine Platform | **Every start** (Open VM Lite needs elevated PowerShell for lifecycle) | Native, with Hyper-V sockets and Plan 9 shares | Rules itself out: admin per start |
| Full Hyper-V (Hyper-V Manager, PowerShell) | Hyper-V, Pro or Enterprise only | Admin or Hyper-V Administrators group | Native | Rules itself out: no Home edition, admin |
| Podman Machine, Rancher Desktop, Docker Desktop | WSL2 or Hyper-V | Installer needs admin | Native | Use WSL2 or Hyper-V underneath, so they don’t remove the blocker |
| Lima, Colima | None on Windows in practice | n/a | n/a | macOS and Linux tools; Lima’s Windows support runs on WSL2 |
| QEMU with software CPU (TCG) | **None** | **None** | Several times slower; Bocker’s own notes say x64 boots under QEMU without KVM in under two minutes | **Fallback** for machines with the hypervisor blocked |
| No VM: serving Linux system calls (silobox, [LiteBox](https://phoronix.com/news/Microsoft-LiteBox-0.2)) | None | None | Native CPU | The no-admin path: a new engine, covered in its own section |

WHP and Virtual Machine Platform are available on Home editions too; Rux’s own check found WHP’s `WinHvPlatform.dll` on Windows 10 Home build 19045. Hyper-V Manager is not.

## Recommended architecture

Add a third machine driver, `whp`, that runs `openvmm.exe` the way the `vfkit` driver runs vfkit. The guest image, bridge protocol, guest agent, path rewriting and port forwarder stay as they are.

What happens from install to shell:

1. `npm install --global @sugatoray-ai/bocker` installs `@bocker/win32-x64`, which now carries `bocker.exe` and a pinned, checksummed `openvmm.exe` (as the macOS packages carry vfkit). No install script, no elevation, so it works with `--ignore-scripts`.
2. The first container command finds no machine and picks a driver: `whp` when WHP answers, `wsl` when only WSL is there, `tcg` (emulation) when neither is. `BOCKER_MACHINE_DRIVER` still overrides.
3. `bocker machine start` fetches the same kernel and `initramfs.gz` the vfkit driver boots, creates `data.img`, and launches OpenVMM detached under `%LOCALAPPDATA%\bocker\machine`:
   - `--kernel` and `--initrd` with the existing command line, serial console to `console.log`;
   - the data disk as a virtio or NVMe disk;
   - one `--virtio-fs` share per fixed drive (`C:\` as tag `c`, mounted at `/mnt/c`), so paths match the WSL driver and `BOCKER_SHARES` is unchanged;
   - `--virtio-vsock-path` pointing at an `AF_UNIX` socket file, OpenVMM’s hybrid vsock relay (connect, send `CONNECT 1024`, then talk to the agent), the same shape as vfkit’s `agent.sock`;
   - `--nic` with Consomme, OpenVMM’s user-mode NAT, so the VM reaches the network through the user’s own Windows stack, VPN and proxy included, with no virtual switch or admin networking;
   - `--processors` and `-m` from `machine.json`, so `--cpus`, `--memory` and `--disk-size` work on Windows, which the WSL driver refuses today.
4. Bocker waits until the agent answers `bocker --version`, exactly as for vfkit, then runs the command through the bridge.
5. Ports: the existing `internal-port-forwarder` mirrors guest listening ports onto Windows `localhost`, TCP and UDP.
6. Docker tools: `system service` and `buildkit serve` keep their Windows named pipes (`bocker_engine`, `bocker_buildkit`) but dial vsock ports 2375 and 2376 instead of starting `wsl.exe` per connection, which also removes the per-connection start-up cost.
7. Stop: the agent’s `PowerOff`; OpenVMM exits when the guest powers off, with a hard kill after the timeout.

Making it feel like WSL:

- **`bocker shell`** (new): a login shell in the VM over the bridge, which already carries a terminal, resizes and Ctrl+C. With a container image, `bocker shell --image workspace` drops into a full distro such as Ubuntu or the repository’s `Dockerfile.workspace`, with `C:\` at `/mnt/c`.
- **Windows Terminal profile:** Bocker writes a JSON fragment under `%LOCALAPPDATA%\Microsoft\Windows Terminal\Fragments`, a per-user location, so “Bocker” shows in the new-tab menu beside PowerShell.
- **VS Code:** the Engine API named pipe lets Dev Containers work; Remote SSH can come later through a forwarded port.

Code changes, in Bocker’s terms: `machine/whp.rs` beside `vfkit.rs` and `wsl.rs`; an `AF_UNIX` hybrid-vsock transport in the bridge client on Windows (it refuses `unix://` and `vsock://` there today); `BOCKER_MACHINE_DRIVER=whp`; `scripts/openvmm.pins` and a fetch or build script like `fetch-vfkit.sh`. The guest kernel needs only the virtio-fs, virtio-vsock, virtio-net and virtio-blk drivers it already loads for vfkit, plus a check that OpenVMM’s bus choice (PCI or MMIO) matches those modules.

## No-admin path: answer Linux system calls in user mode

Feasible, and already demonstrated: silobox, Elfo and Microsoft’s LiteBox each run unmodified x86-64 Linux programs in ordinary Windows processes, with no VM, no admin rights and no Windows feature turned on. silobox and Elfo run Docker images, Compose stacks, nginx, Redis, PostgreSQL and Node.js this way. It is the hardest path in this study and the only one that meets the goal of “install from npm and it just works” on any Windows PC. It is a new engine for Bocker, not a new driver.

**How it works**

1. **Load:** Bocker maps the Linux ELF program and its libraries into a Windows process, and the code runs straight on the CPU. No instruction is emulated, because Linux and Windows on x86-64 use the same machine code.
2. **Catch system calls:** each `syscall` instruction is patched into a jump to Bocker’s handler. Where the bytes can’t be proven to be code before it runs, an `int3` and a vectored exception handler catch it the first time it runs (Elfo’s method; LiteBox ships a `syscall` rewriter crate).
3. **Answer them:** a user-mode “kernel” inside Bocker serves each call with Windows APIs: files, sockets (Winsock), `mmap` as NT sections, `futex` as `WaitOnAddress`, `/proc` and `/dev` made up on the fly.
4. **Processes:** `fork` copies the process, either with NT’s process clone (Elfo) or by copying memory into a spare process kept ready (silobox); `execve` swaps the program inside the same process. Signals are delivered by pausing a thread and changing its registers.
5. **Containers without a Linux kernel:** the engine itself is the kernel, as gVisor is on Linux.
   - Namespaces are per-container tables in the engine: process numbers, hostname, mount table, users.
   - cgroup limits become Windows Job Objects (memory, CPU rate, process count), which any user can create.
   - overlayfs becomes the engine’s own copy-on-write view over the unpacked image layers under `%LOCALAPPDATA%\bocker`; Unix owners, modes and symlinks live in a metadata file, because NTFS can’t hold them without admin rights or Developer Mode.
   - Networking uses the host’s sockets, so VPNs and proxies just work; container names, DNS and published ports are handled in the engine. No raw sockets or nftables.
   - Isolation is an AppContainer or restricted token: fine for your own code, not a boundary for hostile code.
6. **Reuse from Bocker:** the CLI, image pulling and unpacking, the Dockerfile builder and Compose are Rust and can be made portable; today they compile only for Linux (the `engine` feature). youki is replaced, because it needs a real kernel.

**Speed, as the projects report it** (their own benchmarks, not checked here)

| Test | silobox on Windows | Elfo on Windows | Docker Desktop on WSL2 |
| --- | --- | --- | --- |
| Start and remove `alpine` | 0.57 s | 90 ms | 1.48 s / 133 ms |
| CPU-only work | 17.4 s | 3.00 s | 17.6 s / 3.21 s |
| Create processes | 2,000 in 3.0 s | 500 in 1.44 s | 2,000 in 4.9 s / 500 in 0.15 s |
| Small files in a Windows folder | 2,000 in 7.5 s | 2,000 in 0.46 s | 72 s / 0.03 s |
| Redis `SET` per second | 33,000 | 175,000 | 24,000 / 124,000 |

Each project measured on its own PC against its own Docker run, so compare across a row only within one project (Docker’s two values follow the same order). The pattern: CPU work matches Docker, start-up and Windows-folder files are faster, process creation and many small files can be slower.

**Prior art**

| Project | Stars, last push | License | State | For Bocker |
| --- | --- | --- | --- | --- |
| [LiteBox](https://github.com/microsoft/litebox) (Microsoft) | 3,420, Jan 1, 2027 | MIT | Active; has a Linux-on-Windows user-mode runner and a `syscall` rewriter; Linux shim about 20,000 lines of Rust | **Build on it:** the core, with Microsoft behind it |
| [Elfo](https://github.com/erycson/Elfo) | 2, Dec 27, 2026 | MIT | Alpha; Docker-style CLI, build, Compose, published benchmarks | **Borrow:** fork, signals and the container layer |
| [silobox](https://github.com/Joel21/silobox) | not shown by search | GPL-3.0 | Works on Windows and macOS; Linux engine about 74,000 lines of Rust | Ideas only, or run it as a separate program; its code can’t go into Apache-2.0 Bocker |
| [Blink](https://github.com/jart/blink) | 7,636, Dec 19, 2026 | ISC | Mature x86-64 Linux emulator with a JIT; runs on Cygwin; about 10 times slower without its JIT | Emulation fallback, and the way to run x86-64 images on Windows on Arm |
| [flinux](https://github.com/wishstudio/flinux) | 3,595, Mar 31, 2016 | GPL-3.0 | Abandoned; translated code as it ran | History only |
| gVisor (Google) | not checked | Apache-2.0 | Linux-only user-mode kernel | The design model for namespaces and networking inside the engine |

**Limits**

- Only part of Linux’s system call surface will exist at first; a program that needs a missing call fails. Coverage grows by testing real images.
- x86-64 images on x86-64 Windows first. Windows on Arm needs arm64 images and the same trick for arm64’s `svc` instruction, or Blink for x86-64 images.
- No kernel modules, raw devices, privileged networking, `--privileged` or Docker-in-Docker.
- Antivirus or endpoint tools may dislike a program that patches code in memory; signed binaries help.

**Build plan for this path**

| Step | Work | Done when |
| --- | --- | --- |
| A. Spike | Run LiteBox’s Windows runner, then Elfo, on static busybox and an unpacked Alpine root filesystem | `apk add` works as a normal user |
| B. First container | Make Bocker’s image store and unpacking portable; start the entrypoint through the translator | `bocker run --rm alpine echo hello` with no VM and no admin |
| C. Processes and terminal | `fork`, `exec`, signals, pipes, terminals, `bocker shell` | An interactive Alpine shell feels like WSL |
| D. Networking and files | Sockets, container DNS, `-p`, volumes on `C:\` paths | nginx and PostgreSQL pass Bocker’s existing checks |
| E. Limits, build, Compose | Job Objects, `RUN` steps in the translator, Compose | `docker compose up` of a three-service stack |
| F. Compatibility | glibc images, Node.js, Python, Go, Java; a syscall test suite | The images users actually run |

Size: silobox’s Linux engine is about 74,000 lines and LiteBox’s shim about 20,000, so this is a long project. Starting from LiteBox, the first container could come early; the compatibility work never quite ends.

## Fallback tiers

Bocker picks the best tier the machine allows, and `bocker machine doctor` says which one and why.

| Tier | When | What runs | Admin rights | Experience |
| --- | --- | --- | --- | --- |
| 1. WHP VM | Virtualization on, WHP feature enabled | OpenVMM on WHP, with Bocker’s real Linux VM | None at run time | Fast and fully compatible; `--cpus`, `--memory`, `--disk-size` |
| 1a. WHP setup | Virtualization on, WHP feature off | `bocker machine setup` asks for elevation once (UAC) and runs `DISM /online /Enable-Feature /FeatureName:HypervisorPlatform /All`, then asks for a restart | Once | One prompt, then tier 1 |
| 2. WSL | WSL2 allowed and present, WHP not | Today’s `wsl` driver | None after WSL is on | As today |
| 3. No-admin engine | Any Windows PC, nothing enabled | Linux programs in ordinary Windows processes, system calls answered by Bocker (the no-admin section above) | **None, ever** | Near Docker Desktop for most work; some programs not supported yet |
| 4. Emulation | A program tier 3 can’t run, and no hypervisor | QEMU’s software CPU booting the same VM image | None | Everything works, several times slower |
| 5. Remote | VMs and emulation both unsuitable | `BOCKER_HOST` pointed at a Linux host running `bocker guest-agent`, over a new TLS or SSH transport | None | Fast, but the files live on another machine |

The most ambitious product makes tier 3 the out-of-the-box experience, so `npm install` just works for everyone, and offers tier 1 as an upgrade for full compatibility.

**The emulation fallback (tier 4).** Two emulators fit, both needing no admin rights and no Windows feature:

- **QEMU with its software CPU (TCG):** boots Bocker’s existing kernel and `initramfs.gz` unchanged, so youki, cgroups and every kernel feature work exactly as in tier 1. Bocker already boots its image this way in its own tests; its notes say the x64 image boots without KVM in under two minutes. CPU-heavy work runs several times slower (my estimate; not measured here). `qemu-system-x86_64.exe` ships in the Windows package under GPL-2.0, with its source offered as the VM release already does for the guest’s packages.
- **Blink-style process emulation:** emulates only the Linux program, not a whole machine, with a JIT. It pairs with tier 3 (Blink would run the program’s code, the tier 3 engine would answer its system calls), and it is the natural way to run x86-64 images on Windows on Arm. ISC licence.

QEMU is the recommended fallback, because it reuses everything Bocker already has and changes no engine code.

Tier 1a never runs from `npm install`: an install that elevates silently would trip security tools and fail under `--ignore-scripts`. It runs only when the user starts it and the prompt names what it changes.

## Choosable backends

Yes: every tier can be a backend the user picks with one variable, WSL stays the default wherever it works, and anyone without admin rights gets a working no-admin backend. Two refinements to the first sketch make it work with npm:

- **Reuse Bocker’s existing variable, `BOCKER_MACHINE_DRIVER`**, rather than adding `BOCKER_BACKEND`. The code already reads it (today it accepts only `vfkit` and `wsl`); a second variable would do the same job. `BOCKER_BACKEND` can be accepted as an alias.
- **The choice takes effect at run time, not during `npm install`.** Bocker ships no install script, so it works under `--ignore-scripts`, and npm installs optional dependencies by operating system and CPU only, never by a variable. What you choose at install time is which backend package to add; the variable or a saved setting decides which one runs.

**Values**

| Value | Backend | Kind | Needs | Licence of what Bocker ships |
| --- | --- | --- | --- | --- |
| `auto` (default) | Picks as below |  |  |  |
| `wsl` | WSL2, today’s driver | VM | WSL2 on | None shipped (Microsoft’s) |
| `whp` | OpenVMM on WHP | VM | WHP feature | MIT |
| `qemu` | QEMU; `whpx` acceleration when WHP is on, software CPU otherwise | VM | Nothing | GPL-2.0, source offered |
| `litebox` | LiteBox runner, no VM | Process | Nothing | MIT |
| `elfo` | Elfo loader, no VM | Process | Nothing | MIT |
| `remote` | A Linux host named by `BOCKER_HOST` | Remote | Network access | Apache-2.0 (Bocker) |
| `vfkit` | macOS only, as today | VM | macOS 13+ | Apache-2.0 |

**Where the choice comes from,** first match wins: the `BOCKER_MACHINE_DRIVER` variable; a saved setting that `bocker machine use litebox` writes to `%LOCALAPPDATA%\bocker\config.json`; then `auto`. To make a choice stick without admin rights, either `bocker machine use NAME` or `setx BOCKER_MACHINE_DRIVER NAME` (per user). Switching keeps each backend’s images and data in its own folder, so switching back loses nothing.

**`auto`, in order** (each is checked, not assumed):

1. `wsl`, when WSL2 really works: `wsl.exe` alone proves nothing, because Windows ships a stub that offers to install WSL. Bocker checks `wsl --status` and that the `bocker` distribution can start.
2. `whp`, when the WHP backend package is installed and WHP answers.
3. `litebox`, then `elfo`, whichever is installed (LiteBox first as the Microsoft-maintained one; my choice, easy to flip).
4. `qemu`, when installed.
5. Otherwise Bocker stops and `bocker machine doctor` explains what to install.

The main npm package should carry one no-admin backend by default so that step 3 always finds something; that is what makes “npm install and it just works” true for everyone.

**`bocker machine doctor`** prints, for each backend: installed or not, available or not and why (for example “WHP feature off: run `bocker machine setup` as administrator”), and which one `auto` would pick and where the current choice came from (variable, setting or auto). For example:

```text
Backend: wsl (auto; WSL2 works)
  wsl      available  WSL 2, distribution 'bocker' ready
  whp      missing    npm install -g @bocker/backend-whp-win32-x64
  litebox  available  bundled
  elfo     missing    npm install -g @bocker/backend-elfo-win32-x64
  qemu     available  software CPU (WHP off), slow
```

**The backend interface.** VM backends and process backends differ in one place: where Bocker’s engine runs.

- **VM backends** (`wsl`, `whp`, `qemu`, `vfkit`) run Bocker’s real Linux engine in the VM, and everything else goes through the existing bridge. Each implements: `probe` (available, and why not), `start` with resources, `stop`, `status`, `remove`, and `connect`, which returns the bridge transport (wsl.exe stdio, vsock over a Unix socket, or QEMU’s vsock). Shell, files, networking and images then work exactly as on macOS: `bocker shell` over the bridge, drive shares mapped to `/mnt/c`, the port forwarder, images in the guest. `whp` and `qemu` boot the same kernel and initramfs with the same devices, so they can share most of one driver; `qemu` is also the easiest to run in Bocker’s Linux CI, which already boots the image under QEMU.
- **Process backends** (`litebox`, `elfo`) have no guest, so Bocker’s engine runs on Windows: it pulls, unpacks and builds images, assembles each container’s file tree and keeps its namespaces, limits and networks. It asks the backend only to run Linux programs: `probe`, `spawn` (program, arguments, environment, working folder, file tree with its mounts, limits as a Job Object, terminal or pipes), `signal`, `wait`, `resize`, and `ports` (which sockets a container listens on). `bocker shell` spawns `/bin/sh` with a Windows console, files are the Windows folders the mounts name, and networking is the host’s own sockets.
- **Same commands either way:** `bocker run`, `exec`, `ps`, `logs`, `build`, Compose and the Engine API named pipe behave the same; only `bocker machine` options that make no sense for a backend (for example `--memory` for `wsl`) say so.

**npm packaging**

| Package | Holds | How it arrives |
| --- | --- | --- |
| `@bocker/win32-x64` | `bocker.exe`, with the LiteBox backend built in as a library | Optional dependency of the main package, as today |
| `@bocker/backend-whp-win32-x64` | `openvmm.exe`, pinned | Added by the user |
| `@bocker/backend-qemu-win32-x64` | `qemu-system-x86_64.exe` and its firmware | Added by the user |
| `@bocker/backend-elfo-win32-x64` | The Elfo loader, pinned | Added by the user |
| `@bocker/vm-win32-x64` | The VM image, for `whp` and `qemu` | Added by the user, or downloaded on first use, as today |

The backend packages are never dependencies of the main package, for the reason Bocker’s docs already give for the VM image packages: npm installs dependencies before Bocker can read any setting. So a choice at install time looks like:

```powershell
npm install --global @sugatoray-ai/bocker @bocker/backend-qemu-win32-x64
setx BOCKER_MACHINE_DRIVER qemu
```

`bocker machine use NAME` can also download a missing backend from GitHub Releases with a pinned checksum, the same checks as `bocker machine fetch`, and names the npm package to install where GitHub is blocked.

**Licences:** OpenVMM, LiteBox and Elfo are MIT, so they can ship inside or beside Apache-2.0 Bocker with their notices. QEMU is GPL-2.0: it ships as a separate program in its own package, with its source offered from the same release, as Bocker already does for the VM’s packages. WSL is Microsoft’s and nothing of it ships. Elfo is one person’s alpha project, so pin its version and be ready to carry it.

**What this changes in the build plan:** a new first step, moving `vfkit` and `wsl` behind the backend interface with no change in behaviour; then `qemu` and `whp` as one VM driver; then the process-backend interface with LiteBox (steps A to F of the no-admin section), and Elfo as a second implementation once the interface is stable.

## Hard limits and risks

**Hard limits**

- **A real Linux VM needs one admin step.** Every hardware-accelerated VM on Windows needs an optional feature (WHP, Virtual Machine Platform or Hyper-V), and enabling a feature needs an administrator. The no-admin engine avoids it by not using a VM, at the price of partial Linux compatibility.
- **What bypassing WSL buys in a locked-down company:** independence from WSL’s own policies (Intune and Group Policy can block WSL specifically), from WSL’s shared kernel and `.wslconfig`, and from WSL networking problems with corporate VPNs. It does not beat a policy that turns off the hypervisor or blocks WHP itself; there, only tier 3 or tier 4 remain.
- **Application control can still block binaries.** WDAC or AppLocker policies that forbid unsigned programs in user folders would stop `openvmm.exe` and `bocker.exe` under the npm folder, whatever the hypervisor route.

**Risks and mitigations**

| Risk | Why it matters | Mitigation |
| --- | --- | --- |
| OpenVMM’s CLI is not a stable interface | Its own docs say options may change between releases | Pin a version and checksum, as vfkit is pinned; later, link its Rust crates into `bocker.exe` |
| OpenVMM Windows binaries | I did not confirm that its releases ship a ready Windows build | Build it in Bocker’s Windows CI from the pinned tag (MSVC target) |
| File-sharing speed | virtio-fs on Windows maps every guest file call to Win32 calls; WSL’s `/mnt/c` is slow for the same reason | Keep images and build caches on the data disk; try OpenVMM’s `--virtio-fs-shmem` mode |
| Hybrid vsock over `AF_UNIX` on Windows | The key control channel; Windows has `AF_UNIX` since Windows 10 1803, but this pairing is untested | First thing the spike checks; fall back to OpenVMM’s named-pipe serial or a Consomme forwarded TCP port |
| Testing | GitHub’s Windows runners likely lack nested virtualization; Jerboa tested on an EC2 Windows host with it | OpenVMM also runs on Linux with KVM, so the real VMM can run in Linux CI; a cloud Windows host for the WHP checks |
| Antivirus and SmartScreen | An unknown unsigned VMM that maps memory can look suspicious | Authenticode-sign `bocker.exe` and `openvmm.exe`; files npm extracts carry no download mark, so SmartScreen rarely prompts |
| Windows 10 | Consumer support ended in October 2025; QEMU tests WHP from version 2004 | Support Windows 10 2004+ on a best-effort basis; Windows 11 is the target |
| Windows on Arm | WHP for arm64 needs Windows 11 24H2 with 2025 updates | OpenVMM supports arm64 on WHP; ship after x64 |

**Licensing:** OpenVMM is MIT, so it can ship inside the npm package with its notice. QEMU, for tier 3, is GPL-2.0: shipping its binary means offering its source, as Bocker’s VM release already does for the guest’s packages.

## Phased build plan

Each phase ends in a check on a real Windows machine; the first is a go or no-go gate.

| Phase | Work | Done when |
| --- | --- | --- |
| 0. Spike | On a Windows 11 machine with WHP on, boot Bocker’s published kernel and `initramfs.gz` in `openvmm.exe` by hand, with the data disk, a virtio-fs share of `C:\`, hybrid vsock and Consomme | The guest agent answers `bocker --version` over the vsock socket, and `bocker run --rm alpine echo hello` works through it. **Go or no-go.** |
| 1. Driver | `machine/whp.rs` (start, stop, status, rm, resources in `machine.json`); `AF_UNIX` hybrid-vsock transport in the Windows bridge client; `openvmm.exe` pinned in `@bocker/win32-x64`; tests with a stand-in on Linux and the real OpenVMM on Linux KVM | `BOCKER_MACHINE_DRIVER=whp bocker run …` works as a standard user |
| 2. Parity | Drive shares, port forwarder, Engine API and BuildKit pipes over vsock, `bocker machine doctor` | Docker CLI, Compose and `docker build` work with no WSL installed |
| 3. Feels like WSL | Driver auto-selection, `bocker machine setup` (one UAC prompt), `bocker shell`, the Windows Terminal profile | A new Windows 11 user goes from `npm install` to a Linux shell with at most one prompt |
| 4. Fallbacks | Emulation tier with QEMU’s software CPU; remote tier over TLS or SSH | A machine with the hypervisor off still runs containers |
| 5. Hardening | Signing, Windows on Arm, Windows 10 checks, file-sharing tuning; optionally OpenVMM’s crates linked into `bocker.exe` | A user acceptance test on a managed corporate laptop |

The most ambitious end state is one signed `bocker.exe` with the VMM built in: no second program, no WSL, one optional admin prompt, and the same VM image on macOS and Windows.

The no-admin engine has its own plan (steps A to F in its section). It shares nothing with phases 1 and 2 except the CLI and image code, so it can run alongside them, with its spike first.

## Sources

Pages and repositories read on Jan 1, 2027.

- [Bocker: desktop-platforms.md](https://github.com/sugatoray/bocker/blob/main/docs/design/desktop-platforms.md) and the repository at commit 0ce6cb4
- [OpenVMM repository](https://github.com/microsoft/openvmm): its Guide (host platforms, CLI reference for `--virtio-fs`, `--virtio-vsock-path`, `--nic`, `--hypervisor whp`), MIT licence, release tags to v0.6.0
- [Windows Report on OpenVMM, Aug 17, 2026](https://windowsreport.com/microsoft-openvmm-is-turning-into-a-much-bigger-open-source-virtualization-project/)
- [Jerboa PR #392: running without WSL through Spark](https://github.com/JerboaVM/jerboa/pull/392)
- [Rux](https://github.com/repo-tech/rux), [vmmc](https://github.com/dnz-c/vmmc), [RQEM](https://github.com/jojin1709/rqem), [silobox](https://github.com/Joel21/silobox), [Open VM Lite](https://github.com/hdsme/open-vm-lite): READMEs
- [libkrun and libkrunfw on WHPX, Mar 5, 2026](https://a3s-lab.github.io/a3s/blog/en/libkrun-libkrunfw-whpx)
- [QEMU: Windows Hypervisor Platform](https://www.qemu.org/docs/master/system/whpx.html)
- [Phoronix: LiteBox 0.2, Dec 22, 2026](https://phoronix.com/news/Microsoft-LiteBox-0.2)

For the no-admin path: the READMEs of [LiteBox](https://github.com/microsoft/litebox) (and its crate list), [Elfo](https://github.com/erycson/Elfo), [silobox](https://github.com/Joel21/silobox) (and its `engine-linux` source notes), [Blink](https://github.com/jart/blink) and [flinux](https://github.com/wishstudio/flinux). Their speed figures are their own.

From my own knowledge, not checked today: WHP’s availability on Home editions, `AF_UNIX` on Windows since 1803, Windows Terminal fragments, and Windows 10’s end of support in October 2025.
