# complex.h, complex arithmetic, and AArch64's long double functions

*Journal entry #NNN · J86's fourth part (the `libc` lane, TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The item: "The missing headers". This part is `complex.h`. J86 stays open for `wordexp`.*

## What it is

- **`complex.h`**: musl's header, and every file of its `src/complex` (68), in `libc/c/libm`:
  - `cexp`, `clog`, `cpow`, `csqrt`, the trigonometric and hyperbolic functions and their inverses, `cabs`, `carg`, `conj`, `cproj`, `creal` and `cimag`, for float, double and long double;
  - `CMPLX`.
  
  As musl has them, most long double complex functions compute in double (its FIXMEs).
- **Complex multiplication and division** (`libc/c/complex_ops.c`). clang calls a function for `z * w` and `z / w`. The Rust half's support library has float's and double's multiplication (`__mulsc3`, `__muldc3`) and nothing else, so a C program that divided two complex numbers didn't link on either CPU. Now there are:
  - `__mulsc3`, `__muldc3`, `__divsc3` and `__divdc3`, on both (the multiplication too, so that libc.a does not keep the support library's member that has it: see below);
  - `__mulxc3` and `__divxc3` for the x87's long double;
  - `__multc3` and `__divtc3` for AArch64's.
  
  Each is the C standard's own algorithm (Annex G.5.1), as compiler-rt has it, in one template for every type. Infinities and division by zero come out as C says, and division scales the divisor first so its square neither overflows nor underflows.

## A gap found: AArch64's long double functions didn't link

Linking a program that calls every complex function showed that on AArch64 `logl`, `atan2l`, `expl` and most other long double functions had no definition a C program could link to.

J34 had put only seven of musl's long double files on AArch64. It assumed the Rust half's support library had the rest for the 128-bit long double, but it doesn't: what it has of them, `LIBC_RUST_PRIVATE` hides. libc-test didn't show it either. Its long double tables are written for the x87's format only, so on AArch64 its 72 long double tests loop over nothing and call nothing. They "passed".

Now AArch64 builds the same list as the PC (`LIBM_LD_A64 = $(LIBM_LD_X86)`). (The night test found it too, in J34's branch, where tcc's library on AArch64 did not link; the change was made there, and this branch has it from there.) Every long double function links. 15 of them (`logl`, `expl`, `powl`, the hyperbolic ones, `log2l`, `log10l`, `log1pl`, `expm1l`, `erfl`, `lgammal`, `tgammal`) are musl's "TODO: broken implementation" for the 128-bit format: they compute in double. That is as on AArch64 Linux with musl, and better than not linking. The rest (`atan2l`, `sqrtl`, `hypotl`, the trigonometric ones, ...) are musl's own 113-bit code.

**J?-quad** is new, in the libc lane: those 15 in 113 bits.

## What tcc builds

The TCC tests build libc and clib with tcc on TheTaaJ, and three things here broke them (found by a rehearsal of the night test):

- **tcc has no complex numbers** (C11 makes them optional). clib checks them only where the compiler has them; under tcc it says `clib: complex numbers not checked: this compiler has none` and checks the rest.
- **clib's long double constants are hexadecimal**: the x87's nearest to ln 2, e, π and √2, exact in both long doubles, and the tolerances powers of two. A decimal one is read by the compiler with its own long double, so the host's cross tcc (80 bits) and tcc on AArch64 (128) would write different bytes, and the AArch64 TCC test holds the two to the same bytes.
- **The support library's member with `__mulsc3` and `__muldc3`** also holds AArch64's quad multiplication, which calls `__multf3` and others the PC does not have. A normal link never takes that part, but the TCC test links the Rust half whole. With complex_ops.c defining the two, libc.a leaves that member out.

## Checked

- **`make libc-test`:** `complex: 1371366 checks, all the same as compiler-rt's` (new, `libc/c/complex_test.c`).
  - complex_ops.c, built for the host with its names prefixed `taaj_`, against compiler-rt's own `__mulsc3`, `__muldc3`, `__divsc3`, `__divdc3`, `__mulxc3` and `__divxc3`, which the host's clang brings.
  - The same algorithm must give the same bits. That covers every mix of zeros, ones, infinities, NaN, subnormals and huge numbers in all four operands, and 200 000 random ones.
- **`with files clib`:** 16 new checks.
  - `cabs` and `conj`; double, float and long double complex division and long double multiplication;
  - `cexp(iπ) = -1`; `csqrt(-4) = 2i`; `cexp(clog(z)) = z`; an infinity times a number, and a number over zero, infinite;
  - `cabsl`, and `logl`, `expl`, `atan2l`, `sqrtl`, `hypotl` and `powl`.
  - The tolerance is 2⁻⁵⁹ (1.7e-18). On AArch64 it is 2⁻⁴⁹ (1.8e-15) for the three musl computes in double: a check against what is there, not against what isn't.
- The cross tcc compiles clib.c.
- **`boot64-test` and `aarch64-keys-test`:** `library: 201 checks, all passed` on both CPUs. Before this, clib would not have linked on AArch64 with these checks in it.
- **`make conformance64-test` and `make aarch64-conformance-test`:** the table below.
  - `functional/tgmath` passes, and `api/tgmath` builds: clang's `tgmath.h` includes `complex.h`.
  - `api/complex` still doesn't build. libc-test compiles with `-pedantic`, and with `-ffreestanding` (TheTaaJ's C flags) clang calls complex numbers an extension, which a freestanding C99 may leave out. Our header isn't what fails.
  - Nothing that passed before fails. The baselines are updated.
- The full `make test64` is for the night.

## The numbers

libc-test, before (J86's third part) and now:

| | x86_64 | AArch64 |
|---|---|---|
| Before | 292 of 419, 69.7% | 287, 68.5% |
| **Now** | **294, 70.2%** | **289, 69.0%** |

## Testing note

| Do | You should see |
|---|---|
| `with files clib` | `library: 201 checks, all passed`, on either CPU |
| A C program on AArch64 calling `logl(2.0L)` | it links; 0.69314718055994530… to a double's 16 digits |
| `make libc-test` | `complex: 914244 checks, all the same as compiler-rt's` |

Automated: `make libc-test` (in `make kernel64-test`); clib in `boot64-test` and `aarch64-keys-test`; `make conformance64-test` and `make aarch64-conformance-test` (all part of `make test64`).
