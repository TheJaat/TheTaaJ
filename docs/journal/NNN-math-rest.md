# The rest of math.h: libc-test's math from half to 96%

*Journal entry #NNN · J34 (the `libc` lane, TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The item: "`erf`, `erfc`, `tgamma`, `lgamma` and the long double math - declared, not defined". After the flags (J?-mathflags), what stopped most of libc-test's remaining math tests was that they did not link.*

## The numbers

libc-test:

| | x86_64 | AArch64 |
|---|---|---|
| Before (J?-mathflags) | 162 of 419, 38.7%; math 104 pass, 93 don't build | 208, 49.6%; math 150 pass, 40 don't build |
| **Now** | **250, 59.7%; math 192 of 199 (96.5%), all build** | **245, 58.5%; math 187 (94.0%), all build** |

Nothing that passed before fails now. From J89's first run (12.9%, 13.1%), the C library's rate is now 4.6 and 4.5 times what it was.

## What it is

All musl's, from the same release as the rest of `libc/c/libm` (1.2.5, the tarball's checksum checked again):

- **On both CPUs:**
  - `erf`, `erfc`, `tgamma`, `lgamma` and `lgamma_r`, with `signgam`;
  - `remquo`, `sincos`, `exp10` (and its old name `pow10`), `scalb`;
  - the Bessel functions `j0`, `j1`, `jn`, `y0`, `y1`, `yn` (POSIX's);
  - `nexttoward`, `nexttowardf`, and `fmaf`. `fmaf` is musl's own: an `fmaf` through double would round twice.
- **Their float versions are `floats.c`'s:** the double function rounded once more, as the others are. `erff` is one of the `tiny` ones that raise underflow for a subnormal result: near 0, erf(x) is about 1.13 x. `sincosf`, `jnf`, `ynf`, `lgammaf_r`, `remquof`, `pow10f`, `drem` and `dremf` are one line each.
- **The long double functions on the PC:** 55 of them with their helpers, from `acosl` to `truncl`, for the x87's 80-bit long double: musl's C, which handles both 80-bit and 128-bit long doubles. musl also has x87 assembly for some on x86_64; that is not used, and the C is the same everywhere.
- **On AArch64, only what was missing:** the Rust half's support library (compiler-builtins, in `libc.a`) already had most 128-bit functions. That is why AArch64 built 40 more math tests than the PC before this. It lacked only `sincosl`, `exp10l` and `lgammal_r`, which musl's files now give, with their helpers. Its other functions were left alone, so nothing is defined twice.
  - **Corrected by the night test: on AArch64 too, all of them.** The support library's 128-bit functions are hidden (`LIBC_RUST_PRIVATE`), so a C program could not link to them. The TCC tests showed it: on AArch64, tcc's library has the libm files `build.taaj` compiles, and those call `modfl`, `exp2l` and `powl`: `tcc: error: unresolved reference to 'modfl'`. So AArch64 builds the PC's list (`LIBM_LD_A64 = $(LIBM_LD_X86)`); on the 128-bit format musl computes some of them in double (its FIXMEs).
  - `tcc-test.sh` (TheKernel) expects the libm objects `build.taaj` compiles, not every file in `libc/c/libm`: the long double ones come in `libc-rust.o`, as clang built them.
- **`libm.h`** has what musl's internal header gives these files: the long double's bit layouts (`union ldshape`, one per CPU), `fp_barrierl` and `fp_force_evall` (and `FORCE_EVAL` for a long double), `weak_alias`, and the helpers' declarations.
- **`math.h`** declares the POSIX and GNU extras: the Bessel functions, `scalb`, `signgam`, `lgamma_r`, `exp10`, `pow10`, `drem` and `sincos`.
- **The Makefile** builds `LIBC_C_X86` and `LIBC_C_A64`: the same list, with each CPU's long double files.
- **Three TheTaaJ changes to musl's files,** each said in `UPSTREAM`: `exp10.c`, `__invtrigl.h` and `sqrt_data.h` include `libm.h` where musl includes `<features.h>`.

## Still failing in math

- **x86_64, 7:**
  - the `fma` family's edge cases: the sign of an underflowed zero in `fma`, one rounding in `fmaf`, underflow not raised in `fmal`;
  - `exp10l` and `pow10l`: 1.55 ulps where the test allows less;
  - `powf`: rounding upward at `FLT_MAX`;
  - `powl(-1.5, 99985)`: +infinity where an odd power of a negative number must be -infinity.
- **AArch64, 12:** of those kinds, and the scaling ones (`ldexp`, `scalbn`) found before.

The 145 tests that still don't build are now nearly all outside math: the missing headers and functions J89 listed (`semaphore.h`, `regex.h`, `wchar` and the rest).

## In other lanes' files

The `Makefile`: the long double lists. The `libc` lane's own files besides.

## Checked

- **`make libc-test`:** unchanged. `math.c` 150,135,396 checks and libm 45,602,992, none failed.
- **`make conformance64-test` and `make aarch64-conformance-test`:** the table above, nothing worse. The baselines are updated.
- **`boot64-test` and `aarch64-keys-test`.**
- The full `make test64` is for the night.

## Testing note

| Do | You should see |
|---|---|
| `make conformance64-test` | 250 of 419, 59.7%; math 192 of 199 |
| `make aarch64-conformance-test` | 245 of 419, 58.5% |
| A C program printing `tgamma(5.0)`, `erf(1.0)` and `sinl(1.0L)` | `24`, `0.842701`, and sin 1 to the x87's 64 bits |

Automated: `make libc-test` (in `make kernel64-test`), `make conformance64-test` and `make aarch64-conformance-test` (all part of `make test64`).
