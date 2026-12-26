# rows-m9-1: M9's audit - K170's row says what LoongArch has, K166's what the toolchain has and lacks for the ports to come

*Journal entry · TheJat-WSL, 2026-12-23. On k161-2 (f4cfbe71d). Docs only, with no code change. TheKernel as on main (6212584).*

## Why

Before building M9 I checked each of its items against main: the rows, docs/tier1-tests.md, the journals, and `git log --all`. Two rows said less than is true:

- **K170 (LoongArch64)** said only "Tier 2". But entry 442 (`arch-loongarch64`, merged in night-b2) built the port's first step, and `make loongarch64-test` boots it.
- **K166 (the toolchain)** had nothing in its notes. What each port needs from it is the first question for K171-K173.

## What changed

- **K170:** what entry 442 built, how it boots (`-kernel`, not UEFI yet), the opt-in test, and what is left, in the port contract's order: user mode and programs, devices, the other CPUs, init and the shell, a UEFI boot.
- **K166:**
  - host LLVM 23 targets X86 and AArch64 only, so RISC-V's and LoongArch's C is built by the system's clang 18 (night-b2);
  - the Rust bare-metal targets in use, one per CPU, each named;
  - for K171-K173, there is no rustup target for bare-metal PowerPC64 LE, s390x, MIPS64 or SPARC64 (each needs a target JSON and build-std), and their QEMUs are not installed here. Those are system packages, for the user to install;
  - libc's per-CPU files (`setjmp.c`, `fenv.c`) know x86-64, AArch64 and RISC-V, not LoongArch.

## The audit

| Item | On main | Left |
|---|---|---|
| K161 | Done | the shell's 4096s: `k161-2` (this branch's base) |
| K162, K167, K205, K207 | Done | - |
| K163 | Done | a big-endian kernel booted (K172) |
| K164 | Done for virtio | the other drivers: K206 |
| K165 | Done | x86's wired lines through `wired` |
| K166 | (this entry) | each port's target JSON, LLVM targets past X86 and AArch64 |
| K168 | in progress | tier1-tests.md's list; `k168-3` fixed screenoff and wrote aarch64-scrub; users and crypt-root wait for M5's `next~~` |
| K169 | boots to the shell; in test64 (4 parts) | Sv39 for boards without Sv48 |
| K170 | first step | above |
| K171, K172, K173 | nothing | everything, and their toolchains (K166) |
| K174, K175, E7 | the user's decision | - |
| K206 | dt-coherent-1 merged | each driver's syncs, and their tests |
| E6 | nothing | the kernel without the parent's heap, virtio, console and `user/` |

M9's "Done when" asks that RISC-V 64 *and the others in K169-K175* boot to the shell. Four of those ports have no code yet, and three items wait for the user. That is not a night's work; it is said here so that the milestone's size is known.

## Bugs

None found or fixed: docs only.

## Tests

- `python3 tools/journal-check.py`; `python3 tools/ready-check.py`.
- The claims checked against the tree:
  - `Makefile` (KERNEL_LA64_TARGET, USER_RV64_TARGET, the system clang for RISC-V and LoongArch);
  - `rustup target list --installed`;
  - `which qemu-system-*`;
  - `grep` of `libc/c/setjmp.c` and `fenv.c` for each CPU.

## Not done

Everything in the audit's Left column.

## The goals

The milestone's size known before it is promised.

## Testing note

Nothing to test by hand: docs only. Read K166's and K170's rows in `docs/items/era-28.md`.
