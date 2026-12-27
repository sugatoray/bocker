# Formal verification: research notes

Status: **research only, not planned for implementation.** Nothing here has been run against Bocker. These notes record what was looked at (December 2026) so a later session does not start from zero.

## Question

Can Bocker be formally verified with Rattle, or with Lean through the Charon → Aeneas pipeline?

## Short answer

- **Whole program: no.** Neither route can take Bocker as it is.
- **A small pure core: yes**, with Charon → Aeneas → Lean, after moving that logic into its own crate.
- **Rattle: no fit.**
- **Cheaper first step: Kani**, which works on real Rust as it is.

## Rattle

The repository is [`anthropics/rattle`](https://github.com/anthropics/rattle) (`github.com/anthropic/rattle` is a 404). It is not a Rust verifier:

- It is its own "Rust-like, dependently-typed language", with its own compiler and proof assistant (AnTT). Lean appears only in its x86 machine model. To use it, we must rewrite Bocker in Rattle.
- Its README says "Research preview. Not maintained and not accepting contributions" and "not security audited".
- It supports only x86-64 Linux without glibc. Bocker also runs on macOS and Windows hosts.

## Charon → Aeneas → Lean

How it works:

1. Charon extracts Rust functions into LLBC, its intermediate form.
2. Aeneas translates LLBC into a pure functional model in Lean (it can also target Coq, F* and HOL4).
3. Properties are proved about that model in Lean.

Aeneas handles only a safe, simple part of Rust, and most of Bocker falls outside it. Counts below are for `src/packages/bocker/src`, which is about 35k lines.

| Aeneas cannot handle | In Bocker |
|---|---|
| `unsafe`, FFI | about 156 uses, in roughly 23 files (netlink, vfkit, the Windows pipe bridge, process spawning, stats) |
| `dyn` traits, closures, interior mutability, threads | about 42 `dyn` uses, plus the bridge, the Engine API server and event streams |
| I/O and syscalls | most of what Bocker does: containers, networking, the VM, registries |
| Crates it has no model for | `anyhow`, `serde_json`, `ureq`, `rustix`, `tar`, `regex`, and others |
| String and `char` handling | weak support, and most parsers work on `&str` |

### Candidates worth proving

These are pure functions, mostly security-relevant:

1. **User-namespace ID mapping**: `containers/users.rs` (`mapping`, `mappings`). Mapped ranges stay inside the subuid/subgid allotment and never overlap or overflow.
2. **Path resolution inside the container root**: `containers/files/tree.rs`. A resolved path cannot leave the root (container escape). The logic must first be separated from the `rustix` calls.
3. **Port spec parsing**: `containers/ports.rs` (`parse`, `range`). Ranges are well-formed and fit in `u16`.
4. **Image reference parsing and normalising**: `image/reference.rs`. Normalising twice changes nothing, and parsing then printing a reference gives it back unchanged.
5. **DNS message parsing**: `networks/dns.rs`. Never panics and never reads past the end of the input, which comes from containers.

### What it would take

- Move these functions into a pure `bocker-core` crate, which Bocker then calls. The crate has:
  - No `anyhow`, only plain error enums.
  - No I/O.
  - Byte slices or `Vec<u8>` where possible.
- Run Charon and Aeneas in CI. Both are pinned through Nix and run on Linux.
- Write the proofs in Lean. This is the expensive part: days to weeks per property, given some Lean experience.

## Recommended order, if this is ever picked up

1. **[Kani](https://github.com/model-checking/kani)**: a bounded model checker that runs on real Rust, `unsafe` included, with no refactor.
   - Its harnesses are similar to tests, which fits the Red/Green TDD habit of this project.
   - On candidates 1, 3, 4 and 5, it can show that the code cannot panic, overflow or index out of bounds. It can also show that ID ranges do not overlap.
2. **Aeneas + Lean** only for the one or two properties worth a full proof, most likely ID mapping (1) and root confinement (2).

Other Rust verifiers to compare at that point: Verus, Creusot, Prusti.
