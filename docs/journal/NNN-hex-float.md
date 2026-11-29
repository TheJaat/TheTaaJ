# Hexadecimal floating point: %a, and 0x1.8p3 read back

*Journal entry #NNN · J33's first half (the `libc` lane, TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The item: "`%a` in printf; long double done properly (`strtold`, `%Lf`)". This is the hexadecimal half, both ways and for long double too. The decimal half - `strtold` of decimal text, `%Lf` - needs big-number arithmetic and is still to do, so J33 stays open.*

## Why hex floats

`0x1.8p3` is 1.5 times 2^3: binary digits written four at a time. It says a number to the bit, which decimal can only approximate, so it is how C programs and their tests write exact values (libc-test's math tables are full of them). C99 asks `printf` to write them (`%a`) and `strtod` to read them. TheTaaJ did neither:
- `%a` printed the letters `%a`;
- `strtod("0x1p4")` gave 0. Its decimal parsing is Rust's (`core`), which has no hex.

## What it is

- **`printf` `%a` and `%A`** (`libc/c/format.c`):
  - **Three forms, one printer.** Each number is taken apart into sign, kind, the exponent of its leading 1, and the bits after it, from a double or from each CPU's long double: the x87's 80 bits on x86_64, with a leading bit written out; IEEE's 128 on AArch64.
  - **musl's style:** `0x1.8p+3`, normalised with a leading 1, subnormals included (glibc prints those as `0x0.…`). Without a precision, as many digits as the bits need.
  - **With a precision:** rounded to nearest, ties to even. A carry into the leading digit shows as `0x2.0p+0`.
  - **The usual flags and widths:** `#`, `+`, space, `-`, zero padding after the `0x`.
  - **x87's invalid encodings print as `nan`.** An "unnormal" (leading bit clear) and a pseudo-infinity are NaNs to the hardware. A pseudo-denormal is a number.
- **`strtod`, `strtof`, `strtold` read hex** (`libc/c/float.c`):
  - The digits go into a 128-bit integer. Past that, only whether a dropped digit was non-zero is kept: the sticky bit.
  - Then they are rounded once, to nearest with ties to even, to the type's precision (24, 53, the x87's 64, AArch64's 113 bits), a subnormal's included, and scaled exactly. Overflow and results below the normal range set ERANGE.
  - `"0x"` without digits reads as `0`, as C says. Decimal text still goes to Rust's parser.
  - `sscanf`'s `%a` and `%f` read hex too: they read through `strtod`.

## The numbers

libc-test:

| | x86_64 | AArch64 |
|---|---|---|
| Before (entry J?-fenv) | 119, 28.4% | 167, 39.9% |
| **Now** | **123, 29.4%** | **170, 40.6%** |

- **Passing now:** `functional/snprintf`, `functional/strtod`, `functional/strtod_simple` on both CPUs, and `regression/fpclassify-invalid-ld80` (x87's invalid encodings) on x86_64.
- **Readable now, which matters as much:** every math failure prints its numbers with `%a`. Until now the log said `want %a got %a`; now it says, for instance, `acosh(0x1.001f1c62cf304p+0) want 0x1.f8d125ff71ccp-6 got 0x1.f8d125ff71cc2p-6, ulperr 1.853`. That is J34's next look.
- **What the second half must fix** is now readable too: `strtold("12.345")` is right only to a double's 53 bits, and extreme decimal long doubles come out as 0 or infinite.

## Checked

- **`make libc-test`:** `format: 3131 checks, all the same as the host's printf`. They include `%a` with every flag, width and precision for 1,000 random normal doubles, and infinities and NaNs. Fixed expectations cover what the host does differently by design: subnormals, x87 long doubles, and `%.0a`'s ties.
- **`make conformance64-test` and `make aarch64-conformance-test`:** the table above, nothing worse. The baselines are updated.
- **`boot64-test` and `aarch64-keys-test`:** the C programs' printf.
- The full `make test64` is for the night.

## Found by the night test: tcc has no 128-bit integers

The TCC and libmake tests build the C library with tcc on TheTaaJ, and tcc has no `unsigned __int128`: `format.c: error: ',' expected (got 'fraction')`. `libc/c/u128.h` is a 128-bit number that is the compiler's own where there is one and two 64-bit halves where there isn't, with the operations used here (shifts, or, comparison, increment, bit tests, the highest bit). format.c and float.c use it. `make libc-test` builds format.c both ways and holds both to the host's printf. (The same u128.h as the tcc-int128 branch, which needed it later in the queue.)

## Testing note

| Do | You should see |
|---|---|
| A C program: `printf("%a %.1a %La\n", 0.1, 1.96875, 1.0L)` | `0x1.999999999999ap-4 0x2.0p+0 0x1p+0` |
| `strtod("0x1.8p3", NULL)` | 12 |
| `make conformance64-test` | 123 of 419, 29.4% |

Automated: `make libc-test` (in `make kernel64-test`), `make conformance64-test` and `make aarch64-conformance-test` (all part of `make test64`).
