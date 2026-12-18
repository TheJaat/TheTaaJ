# crc32x-1: TaajFS's block checksum by AArch64's CRC32 instructions (K212, fix 2's second half)

*Journal entry #NNN · TheJat-WSL, 2026-12-18. On full-1219-fix-1 (TheTaaJ f25643920, TheKernel 0c2b8b6): hwcap-1, taajfs-crc-1 and its soft-float fix are in it. TheTaaJ: taajfs/src/format.rs, user/src/bin/fsbench.rs. TheKernel: kernel64/scripts/fsbench-test.sh. The design was in mailbox 280 and reviewed by MaK-WSL in 376.*

## Why

taajfs-crc-1 gave x86-64 its fast block checksum and left AArch64 on the tables until the CPU's features could be learnt. Two ways are open now:
- **hwcap-1's `CPU_FEATURES` call**, with HWCAP_CRC32;
- **the ID register itself:** id-regs-1 has the kernel answer a program's `mrs` of ID_AA64ISAR0_EL1, as Linux does.

taajfs is a library with no system calls, used by the host's tools as much as by TheTaaJ's programs. So it reads the register: one trapped instruction per process, and no dependency on the `taaj` crate.

## What changed

- **`block_check`** takes a third way. On AArch64 with the CRC32 instructions (ID_AA64ISAR0_EL1's CRC32 field, bits 16-19, at 1 or more, as the kernel's `hwcaps` reads it), it sums with `CRC32X`, eight bytes an instruction, then `CRC32B` for the rest. It's the same polynomial as the tables, inverted before and after as they are. The answer is asked once and kept in an atomic, as for x86.
- **`block_check_way`** says which way this CPU sums: "PCLMULQDQ", "crc32x" or "tables".
- **`block_check_agrees`** compares `block_check` with the tables at every length from 0 to 600 bytes and every alignment from 0 to 15, with no allocation. It returns the first length and start that disagree. The host cannot run AArch64 code (no qemu-user here), so this runs on TheTaaJ itself.
- **fsbench** runs it first, before anything is timed. It says `fsbench: the block check by WAY: the tables' sum at every length to 600 bytes and alignment to 15`, or fails.
- **fsbench-test** wants that line on every boot. On AArch64 it wants `crc32x`: QEMU's cortex-a72 has the instructions, so a detection that fell back to the tables fails the test.
- **A host test** checks `block_check_agrees` and `block_check_way` on x86-64.
- **Not on soft-float x86-64**, as full-1219-fix-1 left it: the PCLMULQDQ parts stay under `target_feature = "sse2"`. taajfs compiles with rustc 1.100.0 for x86_64-unknown-none, aarch64-unknown-none and aarch64-unknown-none-softfloat.

## Bugs

None found. One cost, measured and kept:

- **Under QEMU's emulation (TCG), crc32x is slower than the tables for big reads.** fsbench64-test's AArch64 boots alone, tables (crc32x switched off) and crc32x alternately, two boots each:

  | run | 8 MiB read into memory, MB/s | 1 KiB small file read, us |
  |---|---|---|
  | tables 1 | 414, 471 | 527, 699 |
  | crc32x 1 | 315, 353 | 566, 638 |
  | tables 2 | 488, 494 | 624, 628 |
  | crc32x 2 | 356, 354 | 520, 665 |

  - Big reads are about 25-30% slower. Small files and writes are the same within the noise.
  - QEMU runs each CRC32 instruction through a helper call, while the tables are plain loads it translates.
  - On an AArch64 CPU, CRC32X sums eight bytes in about a cycle. That is why Linux's arm64 crc32 uses it whenever the CPU has it. The block check runs on every block read and written.
  - Kept for the hardware. But TheTaaJ's AArch64 tests all run under TCG, so their big reads are this much slower. No test has a throughput threshold (fsbench64-test passed). No AArch64 machine here can measure the gain.

## Testing note

- Host: taajfs's tests, 430 passed (`cargo test --release`), the new x86-64 self-test among them (PCLMULQDQ on this host). rustc 1.100.0 compiles taajfs for x86_64-unknown-none, aarch64-unknown-none and aarch64-unknown-none-softfloat.
- **Mutation:** `crc32x::sum` made wrong for 37-byte inputs only (a whole block wrong would fail the mount first). fsbench64-test failed with `fsbench: FAILED - the block check by crc32x disagrees with the tables: 37 bytes from 0`. That also shows the AArch64 boot summed by crc32x.
- fsbench64-test passed with the change, three times. Its x86_64 boots (QEMU's default CPU, without PCLMULQDQ) said "by tables", and its AArch64 boots "by crc32x".
- The four A/B runs are above. A crc32x-off run fails fsbench64-test, as it must ("crc32x" is required on AArch64).
- unsafe-check, aarch64-test and boot64-test passed on this branch.
