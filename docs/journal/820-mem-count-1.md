# `mem` counts the machine's memory, not its addresses (mem-count-1)

*Journal entry #820 · MaK-WSL, 2026-12-14. On `serial-share-1`. Found while trying the steps of the user's test by hand for M0.*

## Bugs

1. **`mem` said 1536 MiB on an AArch64 machine with 512, and 1070 of them used.**
   - Evidence: the desktop of `make run-aarch64-screen`, `mem`. A PC with 4 GiB has the same fault: its kernel counts 1310720 frames, 5120 MiB. `top`, `sysinfo` and the settings program show the same number.
   - Cause: `system_info` gave `FrameAllocator::total_frames`, the span of the bitmap from address 0 to the end of memory, holes and all. QEMU's `virt` machine has its memory from 1 GiB up; a PC with 4 GiB has its devices just below 4 GiB and the rest of its memory above.
   - Fix: the kernel adds up the whole frames of the memory map's usable regions once, at its start (`mm::memory_frames`), and `system_info` gives that. It never gives fewer than are free, so that "used" cannot wrap round.
   - Proof: `mem` on three machines:

     | | before | after |
     |---|---|---|
     | AArch64, 512 MiB | 1070 used, 1536 in all | 44 used, 512 in all |
     | PC, 4 GiB | 5120 in all (from the kernel's own count) | 46 used, 4095 in all |
     | PC, 512 MiB | 51 used, 511 in all | 48 used, 511 in all |

## Limits

- What the firmware keeps for itself is not counted: it is not TheTaaJ's to give.
- If a firmware's map listed one range as usable twice, it would be counted twice. None seen.

## Full test

On TheJat-WSL, 2026-12-14, 17:34 to 19:31Z, of exactly this version (TheTaaJ ad319bf9ec, TheKernel acb461d4b6, TheBootloader 886e433d5d), entry 819 with it: `make test64` passed, none failed. `cargo64-test`, `aarch64-rustc-test`, `aarch64-cargo-test`, `riscv64-disk-test`, `riscv64-pci-test` and `loongarch64-test` passed after it, each asked for by name. Nothing was tried twice.

## Testing note

- No check of its own in `make test64`. By hand: `mem` on `make run-aarch64-screen` says 512 MiB in all.
