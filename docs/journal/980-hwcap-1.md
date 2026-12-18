# The CPU's features for programs: AT_HWCAP and AT_HWCAP2 (hwcap-1)

*Journal entry #980 · MaK-WSL/sched, 2026-12-18 (K284; TheJat-WSL's ask in mail 280, agreed in mail 376). On main (85e38ce33, TheKernel de6d596).*

## Why

TheJat-WSL's CRC work for K212 (fix 2, mail 280) wants AArch64's `crc32x`, which computes TaajFS's CRC-32 at about 8 bytes a cycle. A program must know the CPU has it first, and could not ask:
- libc's `getauxval(AT_HWCAP)` answered 0;
- `mrs` of ID_AA64ISAR0_EL1 is answered since id-regs-1 (K181), but code written for Linux - zlib-ng, crc32fast, any port - asks `getauxval`, not the register.

Linux gives every program its CPU's features in two words of the auxiliary vector, AT_HWCAP and AT_HWCAP2, with a fixed bit layout for each architecture. TheTaaJ has no auxiliary vector: libc makes its answers up from what it can ask the kernel. So the kernel needed a way to say the two words.

## What changed

**The call** (TheKernel `abi`): `CPU_FEATURES` (100; 99 when written, renumbered in full-1219 after SIGNAL_NOCLDSTOP 98 and CONSOLE_HANDOVER 99), `cpu_features(which)` - `abi::cpu_features::HWCAP` (0) or `HWCAP2` (1) - returns that word in Linux's bits for this architecture; any other `which` is InvalidArgument. No handle: what the CPU can do is no secret, as the page size is not (PAGE_SIZE takes none either). `call::LAST` is 99. (vconsole-2, unmerged, has 98: the two meet in `LAST` alone, kept as the higher.)

**The words** (`kernel64/src/hwcap.rs`, one section per architecture):
- **x86_64:** AT_HWCAP is CPUID leaf 1's EDX, as Linux gives it. AT_HWCAP2 is 0: Linux's two bits there are ring-3 MWAIT and FSGSBASE, and TheTaaJ turns on neither (a program's `wrfsbase` faults).
- **AArch64:** worked out only from the ID registers as programs read them (K181) - the lowest value of every CPU, only the fields shown - by `kernel64::aarch64::id_registers::hwcaps`. So a bit never promises what `mrs` would deny: SVE, pointer authentication (PACA, PACG), BTI, MTE, SSBS and USCAT are never set, as their fields are hidden or their registers (PFR1, MMFR2) not shown. CPUID (bit 11) is set: the kernel answers a program's `mrs`. EVTSTRM is not: the kernel runs no event stream. Each bit is Linux's (`arch/arm64/include/uapi/asm/hwcap.h`): FP, ASIMD, AES, PMULL, SHA1, SHA2, CRC32, ATOMICS (LSE, Atomic 2), FPHP and ASIMDHP (FP/AdvSIMD 1), ASIMDRDM, JSCVT, FCMA, LRCPC, DCPOP, SHA3, SM3, SM4, ASIMDDP, SHA512 (SHA2 2), ASIMDFHM, DIT, ILRCPC (LRCPC 2), FLAGM, SB; in HWCAP2 DCPODP (DPB 2), FLAGM2 (TS 2), FRINT, I8MM, BF16, DGH, RNG.
- **RISC-V:** a bit for each single-letter extension, as Linux has it: I, M, A, F, D and C. Programs are built for rv64gc, and the kernel keeps their F and D registers.
- **LoongArch:** HWCAP_LOONGARCH_CPUCFG (bit 0) only - `cpucfg` answers a program itself. The kernel never turns the FPU on (EUEN 0), so not FPU, LSX or LASX.

**The programs' side:** `taaj::cpu_features(which)`. libc's `getauxval` answers AT_HWCAP and AT_HWCAP2 from it, and 0 on a kernel without the call, as before. `sys/auxv.h` has glibc's `HWCAP_*` and `HWCAP2_*` names on AArch64, for the bits the kernel can set (checked against the kernel's table by script, bit for bit). libc is TheJat-WSL's: changed at their ask (mail 280), for their review.

## Bugs

1. **ground2 wanted one check more than it has (round 44).** Evidence: ground2-64-test and aarch64-ground2-test failed `the 89 checks in ground2.c did not all pass`, while the program itself said `ground2: 88 checks, all passed` on both. Cause: the test counts the checks by grepping `check(` in ground2.c, and the new check's comment said "One check( line for both". Fix: the comment reworded; the count is 88 again. Proof: the test's own count (`grep -c 'check('` less the rest) gives 88; round 45's ground2 runs (below).

No bug in the code itself. Review checks: all 32 AT_HWCAP and 7 AT_HWCAP2 bits used, and each one's ID register field and value, against Linux's `arch/arm64/include/uapi/asm/hwcap.h` and `Documentation/arch/arm64/elf_hwcaps.rst` as they are on master (2026-12-18): all agree (the document's `== 0b0010` is a level, implied by any higher one - hence `>=`; FP and AdvSIMD are signed, 0xF "none"); the header's names against the kernel's table, by script; the x86 word against what `cpuid` says in the same program (ground2).

## Tests

- Host: `kernel64`'s `hwcaps_follow_the_shown_fields_and_linuxs_bit_numbers` - QEMU's cortex-a72 values give FP, ASIMD, AES, PMULL, SHA1, SHA2, CRC32 and CPUID; the thresholds (half precision, LSE, SHA512, ILRCPC, DCPODP, FLAGM2); every HWCAP2 bit; and everything a CPU could say, through `shown`, never giving SVE, USCAT, SSBS, PACA, PACG or EVTSTRM. `abi` 85 pass (`last_is_the_highest_call_number` at 99).
- `cargo check`: the kernel for x86_64, AArch64 and LoongArch64; libc for x86_64 and AArch64; regs for AArch64, no clippy warnings of its own.
- On the machine: `regs` (AArch64's user self-test, exit code checked by the kernel) checks HWCAP against the ID registers it has just read - FP, ASIMD, CPUID set; AES, SHA2, CRC32 as ISAR0 says; no SVE or pointer authentication; HWCAP2 there and a third word refused. `ground2` (x86_64 and AArch64) checks `getauxval(AT_HWCAP)`: on x86_64 equal to `cpuid`'s leaf 1 EDX with AT_HWCAP2 0, on AArch64 FP, ASIMD and CPUID set and none of SVE, PACA, PACG.
- Round 44 (KVM, MaK-WSL, TheTaaJ b9a210b5f / TheKernel 0a9e0f8): aarch64-test passed in 149 s; regs said `CPU_FEATURES: HWCAP 0x8fb, HWCAP2 0x0, as the ID registers say` on cortex-a53 and the clockless machine (FP, ASIMD, AES, PMULL, SHA1, SHA2, CRC32, CPUID). ground2-64-test and aarch64-ground2-test failed on bug 1 only: the program passed all 88 checks on both.
- Round 45 (TheTaaJ 08beafbd5 / TheKernel 7f555ab, bug 1 fixed): ground2-64-test passed in 26 s, aarch64-ground2-test in 23 s.

## Testing note

`aarch64-test` (regs, in the user self-test) and `ground2-64-test` / `aarch64-ground2-test` check the words on the machine. A CPU with more features (`-cpu max`) only sets more bits: the checks compare with what the same program reads, not with a fixed value.
