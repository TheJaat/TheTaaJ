# math.h's exception flags and edge cases: libc-test from 29% to 38% and 49%

*Journal entry #NNN · J?-mathflags, a new item of Era 20 (the `libc` lane, TheJat-VM's, run from TheJat-WSL while TheJat-VM is away), numbered at merge. Written by day, with quick checks only. With `%a` (entry J33's first half) the math tests' failures became readable; most were not wrong answers but wrong flags - the inexact, underflow, invalid and divide-by-zero C asks a function to raise - and a few edge cases. This fixes them. J34's own work (`erf`, `tgamma`, the long double functions) is still to do.*

## The numbers

libc-test:

| | x86_64 | AArch64 |
|---|---|---|
| Before (J33's hex half) | 123, 29.4% | 170, 40.6% |
| **Now** | **162, 38.7%** | **208, 49.6%** |
| Math alone, now | 104 of 199 pass, 2 fail, 93 don't build | 150 pass, 9 fail, 40 don't build |

Nothing that passed before fails now. From J89's first run, 12.9% and 13.1%, the rate has nearly tripled on x86_64 and nearly quadrupled on AArch64.

## What was wrong, and the fix

- **The compiler threw flags away.** musl's `log1p(-1)` returns `x/0.0` to raise divide-by-zero. Clang, knowing `x` is -1, folded that to the constant -infinity, and the flag went with it. Even `-ffp-exception-behavior=maytrap` lets constant folding drop flags. So libc's C half is now compiled with `-ffp-exception-behavior=strict`.
- **…and strict made `<` signal.** Under strict rules, `<` and `>` are the hardware's signalling comparisons, and a NaN raises "invalid". TheTaaJ's own code compared numbers that can be NaN that way: `acosh`'s domain check, `floor`, `ceil`, `round`, and `floats.c`. They now use `isless`, `isgreater` and the rest, the quiet comparisons C has for this. musl's own code tests NaNs by their bits, and needed nothing. The regression check caught the first of these: four tests that had passed began to fail, and the run said so.
- **Float functions lost underflow.** `floats.c` makes each float function from its double twin, which is close to `x` for tiny `x`. In a double the result isn't small, and musl rightly returns `x` itself without a flag. Rounded to a float it is subnormal and should have said "underflow, inexact". For `sin`, `tan`, `asin`, `atan`, `atan2`, `sinh`, `tanh`, `asinh`, `atanh`, `expm1` and `log1p`, a non-zero argument never gives an exact answer: the value is transcendental. So a subnormal float result raises both flags (`tiny()`).
- **Our own functions** (`libc/c/math.c`), each now raising its flag with a `volatile` operation that does what the flag says. It is the same C for clang and for TCC, which compiles this file on TheTaaJ.
  - **`sqrt`** never said "inexact", and rounded to nearest in every rounding mode. It now does both as C asks: inexact unless the root is exact, and up, down or toward zero as `fegetround()` says.
  - **`nextafter`, `nextafterf`:** underflow to a subnormal or zero, overflow to infinity.
  - **`ilogb`:** "invalid" for 0, infinity and NaN. **`logb(0)`:** divide-by-zero.
  - **`nearbyint`, `nearbyintf`:** rint, but without the inexact rint raises: their one difference.
  - **`round(inf)`:** was `inf - inf`, "invalid"; numbers too big to have a fraction now return at once.
  - **`hypot`** of two huge numbers raised a stray overflow: its test of whether the smaller one matters computed `b * 2^60`. It compares exponents now.
  - **`fmin(+0, -0)` is -0 and `fmax(-0, +0)` is +0**, as IEEE 754-2019 and musl have it. C leaves it to the library, and glibc returns its first argument, so libc's host test now writes this case down instead of asking glibc.
- **`ldexpl`, and so `scalbnl`,** tested for infinity with `x - x`, which is "invalid" for an infinity. It asks `isinf` now.

## Still failing in math (x86_64)

- `fma`: one sign of a zero. `fma(-2^-1000, 2^-100, +0)` should be -0: the exact product is a negative number that underflows.
- `powf`: one case in rounding upward, `powf(FLT_MAX, 1)`. The double `pow` rounds just past `FLT_MAX`, and the float overflows.
- On AArch64 more math builds, and 9 fail: the same `fma` and `powf`, `hypot`, and `ldexp`, `scalbn`, `scalbln` with their float versions. Those are all scaling by a power of two, which goes through `ldexpl`; on AArch64 that is the 128-bit long double, done in software (`fp128.c`). That is the place to look.
- Then J34: the 93 (x86_64) and 40 (AArch64) math tests that don't build need the long double functions, `erf`, `erfc`, `tgamma`, `lgamma`, `remquo` and `nexttoward`.

## In other lanes' files

`Makefile`: `-ffp-exception-behavior=strict` on libc's C half, for both CPUs.

## Checked

- **`make libc-test`:** `math.c`'s 150,135,396 checks against glibc, 0 failed (fmin and fmax of opposite zeros now written down). libm's 45,602,992 checks, 0 too far off. `format`, `stdio`, `scan` and the rest unchanged.
- **`make conformance64-test` and `make aarch64-conformance-test`:** the table above, nothing worse. The baselines are updated.
- **`boot64-test` and `aarch64-keys-test`.**
- The full `make test64` is for the night.

## Testing note

| Do | You should see |
|---|---|
| `make conformance64-test` | 162 of 419, 38.7% |
| `make aarch64-conformance-test` | 208 of 419, 49.6% |
| A C program: `feclearexcept(FE_ALL_EXCEPT); sqrt(2.0);` then `fetestexcept(FE_INEXACT)` | Non-zero: the root of 2 is not a double |

Automated: `make libc-test` (in `make kernel64-test`), `make conformance64-test` and `make aarch64-conformance-test` (all part of `make test64`).
