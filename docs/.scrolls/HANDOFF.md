# HANDOFF.md — Change of Guard

## Current state

PR #110 (`claude/funny-gates-pgspc0` into `codex/add_bocker`) is open. The user does not want to merge yet.

The user wants Bocker to work like Docker Desktop: one `npm install` on Linux, macOS and Windows. The plan is the accepted design note `docs/design/desktop-platforms.md`, in five phases. **Phase 1 is done** (`35c93e0` plus a follow-up):

- **Packages.** `@sugatoray-ai/bocker` installs everywhere. It has no `os`/`cpu` and no `native/`, and its `optionalDependencies` pin `@sugatoray-ai/bocker-linux-x64` and `-linux-arm64` to the same version.
- **Launcher.** `bin/platform.cjs` looks in `native/<platform>/` first (checkout), then the platform package (Node resolution, which also finds a global sibling). Its messages:
  - macOS/Windows: managed Linux VM not available yet; use Lima/UTM/OrbStack or WSL2 meanwhile; exit 125.
  - A missing Linux package: named, with `--omit=optional` and tarball advice.
  - An unknown platform.
- **Build.** `scripts/build-linux.sh x64|arm64` replaces `build-linux-x64.sh`. It pins aarch64 libseccomp, uses `cargo zigbuild` when there's no musl cross compiler, and takes `BOCKER_YOUKI_ARCHIVE`.
- **Staging.** `scripts/stage-platform-package.cjs` writes `npm/<platform>/` (ignored) with the binaries, `THIRD_PARTY.md` and `licenses/`. `scripts/check-package.cjs` checks the main manifest.
- **Network.** This session moved to a new personal environment, `devx`, which allows `dl-cdn.alpinelinux.org` and GitHub hosts. `codeload.github.com` still refuses youki (GitHub access is per repository here); `git archive` of the tag reproduces the pinned archive (see WISDOM).

## Verification

- `node --test tests/packages/bocker/platform_packages.cjs tests/packages/bocker/attach_launcher.cjs`: 25 pass. The 19 platform tests failed first.
- Both architectures built here with cargo-zigbuild as static musl executables.
- Under `qemu-aarch64-static`, the arm64 `bocker` ran as `tester`: `--version` (0.3.0), `images`, `network ls` and `ps -a`. youki can't re-exec itself under qemu without binfmt.
- Real tarballs, installed with `npm install -g --prefix` as `tester`:
  - the platform tarball and the main tarball together: `bocker --version` and `network ls` work;
  - the main tarball alone: the missing-package message, exit 125;
  - the arm64 tarball on x64: `EBADPLATFORM`.
- No Rust code changed, so the Rust suites weren't rerun; they all passed at `97bd6d8`.

## Open work

- **Next: phase 2, the guest image.** A kernel and root filesystem with Bocker, youki, `nft` and `uidmap`, cgroup v2 and unprivileged user namespaces, per architecture, published with a SHA-256 checksum and downloaded on first use. Then:
  - phase 3, the command bridge (client and guest agent, argv, stdio, TTY, signals, exit code, path rewriting), testable here over a Unix socket;
  - phase 4, macOS (Virtualization.framework, virtiofs, port forwarder, signing with the virtualization entitlement), which needs the user's Mac for end-to-end checks;
  - phase 5, Windows (WSL2 `wsl --import`).
- **Publishing.** Nothing is on the npm registry. Publish the platform packages before the main package.
- **User to-dos:**
  - run `shared_namespace.sh` on a Linux machine (see PLAN);
  - run containers with the arm64 build on an arm64 machine.
- **Breaking changes to call out on release:**
  - `inspect` returns an array;
  - `ps` columns changed;
  - privileged containers are refused on user-defined networks;
  - networked containers share one user namespace and need `uidmap` for non-root users;
  - outbound access needs `nft` (with `tproxy` for UDP) and carries no ICMP;
  - the build script was renamed, and the main npm package no longer contains binaries.
- **Gaps** are unchanged apart from platform packaging: SCTP, volume drivers, `ps`/`inspect` formats, image file ownership, the stricter capability defaults.
