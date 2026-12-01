# The rest of wordexp, and AArch64's long double to its last bits

*Journal entry #NNN · J108 and J106, in one branch (`libc-1`), stacked on `ipc-3`. Written on TheJat-WSL/ci. Both are Era 20's, the `libc` lane's.*

## Why

- **J108.** libc-test's `functional/wordexp` still failed, with 50 complaints after entry 237. They were the shell's (`libc/src/sh.rs`): it had no `printf`, no POSIX 2024 `$'...'`, other error codes than the test wants, and a check before expanding that misread some quoting.
- **J106.** On AArch64 `long double` is IEEE's 128-bit format, 113 bits of mantissa. musl computes 16 of its functions in double for it, marked "TODO: broken implementation": `logl`, `expl`, `powl`, and the rest. Their answers were right to a double's 53 bits, so wrong past the sixteenth digit of 34. Entry 216 found them and named the item.

## What it is

### J108: the shell's words as libc-test has them

All 50 complaints are gone: `functional/wordexp` passes, on both CPUs. In libc's shell and its wordexp check:

- **`printf` is built in**: `%s %b %c %d %i %u %o %x %X %%`, with flags, width and precision. The format is reused while arguments are left, as POSIX has it.
- **`$'...'`**, POSIX 2024's quoting with C's backslash escapes (`\n`, `\t`, `\xHH`, octal, `\cX`, ...). Inside double quotes it is a `$` and a `'`.
- **Error codes:**
  - `${NAME?word}` on a variable not set is WRDE_SYNTAX, as is arithmetic that is not arithmetic (`$((X(+)1))`, `$(("1"))`), with nothing said on standard error unless WRDE_SHOWERR asks.
  - A `(` or `)` alone is WRDE_SYNTAX, or WRDE_BADCHAR with WRDE_NOCMD.
- **A `#` starting a word starts a comment**, to the end of its line.
- **Where `$((...))` ends** is found past quotes and past `${...}`, in the check and in the shell alike: `$((${X-))}+1))` is 3 when X is 2. A `#` in arithmetic, or a `$'` in it, is a syntax error.
- **The check's quoting rules with WRDE_NOCMD**, where libc-test asks for musl's strict reading:
  - inside `${...}` only `${` nests a brace, unless the `${` was opened inside double quotes;
  - a `$'` inside `${...}` is refused;
  - in a double-quoted `${...}`, a `'` quotes in a pattern (`%`, `#`) and is refused in a word (`-`, `=`, ...);
  - in arithmetic, a `'` inside double quotes is a character, so `"'$(cmd)'"` is a command substitution.

### J106: AArch64's long double functions in 113 bits

These are now FreeBSD's msun `ld128` code (`libc/c/libm/ld128`), and Arm's for `tgammal`:

- `logl`, `log1pl`, `log2l`, `log10l` (FreeBSD's `s_logl.c`);
- `expl`, `expm1l` (`s_expl.c`);
- `powl` (`e_powl.c`);
- `erfl`, `erfcl` (`s_erfl.c`);
- `lgammal`, `lgammal_r` (`e_lgammal_r.c`, `e_lgammal.c`);
- `sinhl`, `coshl`, `tanhl`, `asinhl`, `acoshl`, `atanhl` (FreeBSD's generic `src/` files, which take their 113-bit kernels from `k_expl.h`);
- `tgammal`, Arm's `tgamma128`, as FreeBSD has it.

Each file keeps its copyright notice. `freebsd.h` is the little they took from FreeBSD's own headers, and `UPSTREAM` says where each came from and what was changed. The PC keeps musl's, which are right for the x87's 80 bits.

## How it works

- **Building.** The Makefile's AArch64 list is the PC's without musl's 16 in double, plus the 13 `ld128` files. FreeBSD's `__kernel_sinl` and `__kernel_cosl` are musl's `__sinl` and `__cosl`, the same code under other names.
- **Testing on the host (`make ld128-test`, in `make libc-test`).** The same files are built on the PC with `gcc -mlong-double-128`, where `long double` becomes IEEE's 128-bit format too, and their names are given a `t_` (`objcopy --redefine-syms`). Each is then checked against GCC's libquadmath, which has the same functions in the same format: 200,000 random arguments over its useful range, the worst difference in ulps, and the special values (zeros, infinities, NaN, what must be NaN).

## Bugs met

- **Two of FreeBSD's ld128 functions were not right to 113 bits.** The host test found both on its first run.
  - `log1pl` kept the low part of `1 + x` in a `double`, which is enough for the 80-bit format but not for 113 bits when `x` is tiny and the answer is about `x`: 4500 ulps out at 1e-20, 3.5e13 at 1e-30. It is a `long double` now, and within 1 ulp. `asinhl` and `atanhl`, which call it, came right with it.
  - `erfl` returned its linear term `x + efx*x` for |x| < 2⁻⁴⁰. That is the 80-bit format's bound; for 113 bits the next term counts down to 2⁻⁵⁷. Between the two it was up to 2³³ ulps out (2.2e9 at 8e-13). It is 2⁻⁵⁷ now, and within 1 ulp.

  Both changes are marked in the files, and written in `UPSTREAM`.
- **My own test's bugs:**
  - spreading arguments over a range of 1e-4000 to 1e4000 divided one by the other, which is infinity, so three functions were tested at nothing;
  - errors were measured in `double`, so answers past 1e308 or under 1e-308 showed infinite error.
  - Both are fixed; neither was the functions'.
- **J108: one rule too wide.** Refusing a `'` in a double-quoted `${X-...}` is what libc-test asks with WRDE_NOCMD. I first applied it always, and a test that wants it accepted without WRDE_NOCMD failed. It is WRDE_NOCMD's only.

## How I checked it

- **`make libc-test`:**
  - `sh.rs`: 39 tests, one new (`the_rest_of_libc_tests_wordexp`): the check's rules case by case, `$'...'`, the arithmetic ends, the error codes, and `printf`.
  - `ld128-test`, new: the worst error of each function against libquadmath:

  | Function | Worst | Function | Worst |
  |---|---|---|---|
  | logl, log2l, log10l | 1 ulp | sinhl, tanhl | 2 |
  | log1pl | 1 | coshl, acoshl | 1 |
  | expl, expm1l | 1 | asinhl | 2 |
  | powl | 0 (both descend from Moshier's code: this check is weak) | atanhl | 3 |
  | erfl | 1 | erfcl | 4 |
  | lgammal | 2 (near its zeros below 0, thousands, as everywhere) | tgammal | 7, 8 below 0 |

  Before, each of these was out by up to about 2⁵⁹ ulps: a double's precision (2⁻⁵³ of the answer, where an ulp is 2⁻¹¹²).
- **`clib`** on AArch64 (`aarch64-keys-test`, and built by tcc on TheTaaJ in `aarch64-tcc-test`) asks six identities to 113 bits, such as `expl(logl(3)) = 3` and `coshl(1) + sinhl(1) = expl(1)`. In double they were out by 2⁻⁵³. The constant checks are 2⁻⁵⁹ on both CPUs now, as the x87's constants allow.
- **The conformance tests**: `functional/wordexp` passes on both CPUs, and the baselines say so. Nothing that passed fails.
- **Boot tests by hand, all passed:** `boot64-test`, `aarch64-test`, `aarch64-keys-test` (`library: 227 checks, all passed`, the six new among them; 221 on the PC), `aarch64-tcc-test` and `tcc64-test` (clib built by tcc on TheTaaJ), `conformance64-test`, `aarch64-conformance-test`, `languages64-test`, `make64-test`, `basics64-test`, `tools64-test`, `pipe64-test`.
- The full `make test64` is for the night.

## Not done

- **libc-test's long double tables** are the x87's only, so on AArch64 its long double tests still call nothing (entry 216). `ld128-test` is what checks these.
- **musl's long double complex functions** still call the double ones. Entry 216 named them; they are another item's.

## What I learned

Taking proven code to a new format still needs testing in that format. FreeBSD's ld128 code had two places where the 80-bit format's assumptions survived: a `double` that was wide enough there, and a bound computed for 64 bits. A reference in the same format was the only thing that could show them. GCC's libquadmath was on this machine all along.

## Testing note

| Do | You should see |
|---|---|
| `make libc-test` | `ld128: 17 functions within their bounds of libquadmath's (2 ulps, more for 4), and their special values` |
| `make aarch64-keys-test` | `library: N checks, all passed` |
| In TheTaaJ's shell: `sh -c 'printf "%s-%03d\n" a 7'` | `a-007` |

Automated: `make libc-test`; `make conformance64-test`, `make aarch64-conformance-test`, `make test64`.
