# symbols-256k-1: the kernel's symbol block 256 KiB - round 4's kernel outgrew 128 KiB

*Journal entry · MaK-WSL, 2026-12-24. On night-r5-1 (round 4). TheKernel: abi/src/symbols.rs, kernel64/scripts/fill-symbols.py. TheTaaJ: tools/fill-symbols.c.*

## Why

Round 4's final rerun (r5-final-1): every part passed but netdebug64-test, which stopped before booting at its kernel's build: "fill-symbols: 1865 functions need 131255 bytes; the block has 131072 (symbols::BLOCK_SIZE)".

## Bugs

1. **The kernel's symbol table no longer fit its block.**
   - **Evidence:** build/repeat/1/make.log of r5-final-1, the line above, then "make[1]: *** [Makefile:2701: netdebug64-test] Error 1".
   - **Cause:** the block is a fixed 128 KiB of the kernel's read-only data (`backtrace::TAAJ_SYMBOLS`), filled after linking. Round 4 joined M5 to M8's kernel work (K92, K251, K288, swap-restart-1, swap-stall-1 and more); its kernel's function table passed 128 KiB by 183 bytes. Not a fault of any one branch.
   - **Fix:** 256 KiB, in the three places that hold the number: `abi::symbols::BLOCK_SIZE`, `fill-symbols.py` (every kernel's build) and `tools/fill-symbols.c` (the self-build's), each pointing at the others. Twice the room, so the next few milestones fit; the cost is 128 KiB more read-only data in the kernel image, never copied. The profiler takes the block's size from its memory object (`taaj::memory_size`), so it needs no change.
   - **Proof:** abi's tests (103) pass; the boots that build and read the table are in round 4's testing notes: netdebug64-test, boot64-test (a backtrace's names), aarch64-test, and the profiler's.

## Tests

- `cargo test` in kernel/abi: 103 passed.
- The boots: see round 4's testing notes (r5-final-2).

## The goals

A kernel that names its own functions in a backtrace, whatever it grows to.

## Testing note

Automated: `make netdebug64-test`, `make boot64-test`, `make aarch64-test`.
