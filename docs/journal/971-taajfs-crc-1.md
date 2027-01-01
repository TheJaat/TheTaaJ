# taajfs-crc-1: TaajFS's block checksum by carry-less multiplication on x86-64 (K212, fix 2)

*Journal entry #971 · TheJat-WSL, 2026-12-18. On full-1218-fix-1 (96e0168f8). TheTaaJ: taajfs/src/format.rs. Design in mailbox 280, reviewed by MaK-WSL in 376 with one addition: the test also run with `-Ctarget-cpu=x86-64`.*

## Why

Every block read through a version-8 pointer is checked, and every block written is summed, with `block_check` (CRC-32, the reflected 0x04C11DB7). Through sixteen tables ("slicing by 16") that is about 3.2 GB/s on the host. K212's fix 1 (taajfs-read-1) took the copies out of the read path, so the sum is now most of what a big read costs. x86-64 CPUs since 2010 have PCLMULQDQ, which does the same sum by folding sixteen bytes at a time.

## What changed

- **`block_check` picks its way once per call.** On x86-64 with PCLMULQDQ, a block of 64 bytes or more is summed by `clmul::fold`, and the bytes after its last whole 16 by the tables, continuing the same running sum. Everything else, including every other architecture, uses the tables as before.
- **Detection:** `cpuid` leaf 1, ECX bit 1, asked once and kept in an atomic (0 not asked, 1 yes, 2 no). Two threads asking at once both store the same answer. Only PCLMULQDQ and SSE2 are needed, and TheTaaJ's x86-64 programs are built with SSE2, so their XMM registers are saved already.
- **The fold** is Intel's "Fast CRC Computation for Generic Polynomials Using PCLMULQDQ" (2009), with its constants for this polynomial: four lanes folded 64 bytes at a time, then into one, then 16 at a time, then 128 bits to 64 and a Barrett reduction to 32. SSE4.1's `extract` is replaced by a shift and `cvtsi128_si32`, so SSE2 is enough.
- **`block_check_tables`** is public: the tables alone, on every CPU, for tests and tools that compare.
- **`unsafe`:** the unaligned loads (each from a 16-byte slice, bounds-checked) and the one call into the `target_feature` function, each with its SAFETY comment.

## Bugs

None found in this change.

## Testing note

- **Differential tests**, in `format::clmul::tests`. The fold is compared with the tables:
  - every length from 0 to 600 bytes, at every alignment 0-15;
  - 4092, 4096, 4109, 65536 and 65599 bytes;
  - a running sum carried in from four starting values (0, all ones, two others).

  The known sum of "123456789" (0xCBF43926) and `partition::crc32` are checked both ways. They pass with the default flags and with `RUSTFLAGS=-Ctarget-cpu=x86-64`, so runtime detection, not the compiler, picks the path; the fold ran (no "no PCLMULQDQ" line). 427 taajfs host tests pass (all its test binaries); clippy is clean.
- **Mutations caught:** one constant (k3) off by one bit; the Barrett step's lane selector changed; the 16-byte loop stopped early. Each failed the tests.
- **Host speed, 4 KiB blocks:** tables 3180 MB/s, fold 38251 MB/s (12 times).
- **TheTaaJ:**
  - QEMU's default CPU model has no PCLMULQDQ, so the default runs use the tables: boot64, fsbench64 passed.
  - With `TAAJ_CPU=host`, the fold: boot64, fsbench64, tfscrypt64, scrub64, diskfail64 passed.
  - Other architectures (the tables): aarch64, riscv64-disk passed; bigendian-taajfs passed (Miri as s390x: 83 tests, the tables only, in 108 minutes).
- **fsbench64, `TAAJ_CPU=host`, alone on the machine,** 8 MiB file written, read, by memory (MB/s):

| CPUs | Before | After, first run | After, second run |
|---|---|---|---|
| 1 | 285, 1628, 462 | 304, 3496, 595 | 290, 3585, 595 |
| 2 | 275, 1740, 334 | 312, 2850, 386 | 273, 2574, 359 |

  The runs alternated after, before, after, the same build otherwise (format.rs stashed for the before). A big read is about twice as fast on 1 CPU and half again on 2. The small-file times were alike in all three. An earlier after-run, made while another test had just ended, had 2-CPU small-file times three to seven times these: noise, as the alternating runs show.

  Neither run has taajfs-read-1's change, which is on its own branch. Read into memory, the two together take the copy and most of the sum out of a big read.
