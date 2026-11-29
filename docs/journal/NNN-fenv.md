# fenv.h: the floating-point environment, and libc-test from 13% to 28% and 40%

*Journal entry #NNN · J?-fenv, a new item of Era 20 (the `libc` lane, TheJat-VM's, run from TheJat-WSL while TheJat-VM is away), numbered at merge. Written by day, with quick checks only. J89's first run (entry before this) found `<fenv.h>` missing and stopping 199 of libc-test's 419 tests; this adds it, and the two long double functions libc-test's math helper needed next.*

## The numbers

libc-test, before (J89) and now:

| | x86_64 before | x86_64 now | AArch64 before | AArch64 now |
|---|---|---|---|---|
| api (headers) | 17 | 18 | 17 | 18 |
| functional | 19 | 19 | 19 | 19 |
| regression | 17 | 17 | 18 | 18 |
| math | 1 | **65** | 1 | **112** |
| **All, of 419** | 54, 12.9% | **119, 28.4%** | 55, 13.1% | **167, 39.9%** |

Nothing that passed before fails now on either CPU. The baselines (`tools/conformance-ARCH.txt`) are these results.

## What it is

- **`libc/include/fenv.h`:** C99's 7.6, with each CPU's own bits as the constants (musl's values):
  - x86_64: `FE_INVALID` 1 to `FE_INEXACT` 32, the rounding modes as the x87 control word's bits 10-11;
  - AArch64: FPSR's bits 0-4 and FPCR's bits 22-23;
  - `#error` for any other CPU, as the port contract (docs/port-contract.md) asks.
- **`libc/c/fenv.c`:** all eleven functions.
  - **x86_64 has two units, and both count.** SSE does float and double (MXCSR); the x87 does long double (its control and status words). A test reads both units' flags together. Rounding is set in both.
  - **x87 flags can only be cleared, all at once.** The x87 can't set one flag, or clear one alone, without rewriting its whole environment. So clearing some keeps the others by moving them to MXCSR, and raising a flag sets it in MXCSR, as musl does.
  - **AArch64 is one unit:** FPCR and FPSR, read and written directly.
  - Nothing traps: every exception stays masked, so raising one only sets its flag.
- **Each thread has its own environment already.** The kernel saves these registers with a thread's floating-point state: `fxsave64` on x86_64, which holds MXCSR and the x87 words; FPCR and FPSR in AArch64's context switch.
- **`copysignl` and `scalbnl`** (`libc/c/math.c`). With `fenv.h` there, libc-test's math helper compiled, but then 166 math tests failed to link on these two. `copysignl` is built from `fabsl` and the sign bit, and `scalbnl` is `ldexpl` (base 2), as `scalbn` already was `ldexp`.

## What the math tests say now

- **x86_64, 41 failing:**
  - **36 are one kind:** a float function's tiny result should raise UNDERFLOW and INEXACT, and raises nothing (`asinf`, `atanf`, `atan2f` and the rest). The float versions (`libc/c/libm/floats.c`) work through double: the double result isn't tiny, and its conversion to float loses the flags. That is J34's, the rest of the math library.
  - **5 report an error of a few ulps or of the sign of zero** (`fma`, `fmax`, `fmaxf` and two more). Their details are written with `%a`, which `printf` doesn't have yet (J33), so the log shows `%a` where the numbers should be.
- **93 math tests still don't build on x86_64**, against 40 on AArch64. On x86_64 they are mostly the long double functions (`sinl`, `expl`, `powl` ...), which need the x87's 80-bit format written for; AArch64 has more of them. Also `tgamma`, `erf`, `erfc`, the `remquo` family and `nexttoward`. That is J34.

## In other lanes' files

`Makefile`: `fenv` in `LIBC_C`. `tools/conformance-*.txt`: the new baselines.

## Checked

- `make conformance64-test` and `make aarch64-conformance-test`: the tables above, nothing worse.
- `make libc-test`: libc's own host tests.
- `boot64-test` and `aarch64-keys-test`: the C programs.
- The full `make test64` is for the night.

## Found by the night test: what tcc builds

`libmake64-test` and `aarch64-libmake-test` failed: `src/libc/c/fenv.o cannot be read off the disk`. They build the C library with make and tcc on TheTaaJ, and expected an object of every file in libc/c; `libc/c/Makefile.taaj` doesn't compile fenv.c, and tcc's `build-tcc.sh` left it out of the Rust half as well. Now `libc-make-test.sh` (TheKernel) expects the objects `libc/build.taaj` names, and `build-tcc.sh` puts every other member of libc.a - fenv.o among them - in `libc-rust.o`, as clang built it. The same lines as the tcc-int128 branch, which needed them later in the queue.

## Testing note

| Do | You should see |
|---|---|
| `make conformance64-test` | 119 of 419, 28.4% |
| `make aarch64-conformance-test` | 167 of 419, 39.9% |
| A C program: `fesetround(FE_UPWARD)`, then `fegetround() == FE_UPWARD`; `feraiseexcept(FE_INEXACT)`, then `fetestexcept(FE_INEXACT)` | Both true (libc-test's `math/fenv` checks these and more) |

Automated: `make conformance64-test` and `make aarch64-conformance-test` (both part of `make test64`).
