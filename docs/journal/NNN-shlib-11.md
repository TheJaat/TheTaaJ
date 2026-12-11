# libc.so exports its own memcpy, memmove, memset, memcmp, bcmp and strlen (shlib-11)

*Journal entry #NNN · MaK-WSL/sched (Track A), 2026-12-11. On `shlib-9` (which is on `shlib-10`, on `shlib-8`): merge after them.*

## Why

shlib-8 found that libc.so exports none of memcpy, memmove, memset, memcmp, bcmp or strlen (its journal, Bugs).
- **Where they come from:** in TheTaaJ's libc they come from the Rust half's support library, compiler_builtins, which Rust makes hidden.
- **Why programs were fine:** a program has its own copies, from libc_nonshared.a.
- **What broke:** a library loaded later with dlopen is linked with libc.so alone, so it could not call them. liblate.c had to use strcmp instead.

Mailbox 145 asked whose fix it is. TheJat-WSL (mailbox 26): the script is MaK-WSL's (`build-libc-so.sh`). They offered a choice: export compiler_builtins' copies, or have libc's own C versions. Their lean was libc's own, so that the C library owns its ABI.

**Chosen: libc's own** (mailbox, below).
- What libc.so exports is then the C library's decision, not the Rust toolchain's.
- compiler_builtins' symbols, their visibility and even their presence have changed between Rust releases.

Earlier work, from searching every branch (`memcpy`, `libc.so`, `compiler_builtins`): shlib-3's design (helpers kept private, like libgcc.a) and shlib-8's bug. Nothing else.

## What was done

- **`libc/c/mem.c`:** memcpy, memmove, memset, memcmp, bcmp and strlen, in C.
  - Word at a time where both ends are aligned alike; bytes otherwise.
  - memmove goes backwards when the destination starts inside the source.
  - Built with `-fno-builtin`, so that the compiler does not turn the loops back into calls to themselves.
- **`tools/build-libc-so.sh`:**
  - It compiles mem.c into libc.so.
  - It makes the support library's six symbols local in a copy of the Rust half used for libc.so only (`rust-so.a`).
    - **Why local:** a hidden definition linked beside a default one hides both, since the linker takes the most constraining visibility.
    - libc.a and libc_nonshared.a are unchanged, so programs keep their own copies, as before.
  - **It refuses to make libc.so** unless all six are in its dynamic symbols (`llvm-nm -D`).
- **The test library** `liblate.c` now calls libc.so's `strlen` and `memcpy` (`late_copy`). `dlopentest` checks the copy.
  - Before this change, imaged could not have linked liblate.so: a reference to a symbol nobody exports.
- **The host test** `libc/c/mem_test.c` (in `make libc-test`):
  - every length from 0 to 80, at all 16 × 16 alignments of the two ends, against the host's functions;
  - memmove's overlaps both ways;
  - memcmp's sign and bcmp's inequality with one byte changed at each place;
  - strlen at 16 alignments;
  - all under AddressSanitizer and UBSan.

## Bugs

- **shlib-8's bug, fixed here:** libc.so exported no memcpy, memset, memmove, memcmp, bcmp or strlen.
  - **Evidence:** shlib-8's real-files test; a late library calling them could not be linked.
  - **Cause:** they were compiler_builtins' hidden copies.
  - **Fix:** libc's own, exported, as above.
  - **Proof:** the build's export check, and `dlopentest`'s `late_copy` (night).

## The goals

| Goal | Kept? How |
|---|---|
| Fast | Word-sized copies and fills when aligned alike; programs keep their own (compiler_builtins') copies, unchanged |
| Safe | Checked against the host's under sanitizers, every alignment and overlap |
| Microkernel | Nothing in the kernel |
| Portable | Plain C, the same on both CPUs; the export check runs for both |

## Not done

- Other compiler_builtins helpers (`__divdc3`, `__udivti3`, ...) stay private, as GCC's libgcc.a is. A late library that needs one gets it from its own link, as it does with GCC.

## Testing note

Host, in the day:
- `libc/c/mem_test.c`, built as `make libc-test` builds it: "mem-test: memcpy, memmove, memset, memcmp, bcmp, strlen as the host's, every alignment".
- `make libc-shared64` and `make libc-shared-aarch64`: both built. libc.so exports all six (`llvm-nm -D`: the build's own check passed on both CPUs), and `liblate.so` asks for `memcpy` and `strlen` (`U` in its dynamic symbols). libc.so's `memcpy` calls nothing (disassembled): `-fno-builtin` kept the loops loops.

**Boot tests for the night:**
- `imaged64-test` and `aarch64-imaged-test`: dlopentest's liblate.so links against libc.so's memcpy and strlen, and `late_copy` copies; the rest of dlopentest as before.
- `make libc-test` (in `kernel64-test`): the mem test above.
