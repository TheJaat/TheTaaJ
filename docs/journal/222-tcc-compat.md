# What tcc can compile: time.c's lock, clib's complex numbers

*Journal entry #222 · a fix for the TCC test (the `libc` lane, run from TheJat-WSL). Written by day, with quick checks only. No item.*

## Why

`tcc64-test` compiles libc's C half and clib with tcc, on TheTaaJ (`libc/build.taaj`). TinyCC is a small compiler: no `__atomic` builtins, no complex numbers, no 128-bit integers. A check with the cross tcc on the host (`build/tcc/x86_64/cross/taaj-tcc`) of every file the test compiles found:

| File | Error | Since |
|---|---|---|
| `time.c:309` | `__atomic_exchange_n`, `__ATOMIC_ACQUIRE`: none | J103's TZ (the `time-zones` entry) |
| `clib.c`, through `complex.h` | `_Complex is not yet supported` | J86's complex.h (the `complex` entry) |
| `format.c:201`, `float.c:32` | `unsigned __int128`: none | J33's hexadecimal half (the `hex-float` entry) |

## What changed

- **time.c's zone lock is libc's own mutex** (`pthread_mutex_lock`), a call any compiler can make, in place of a spin on `__atomic` builtins.
  - In the host test the two calls go to a spin lock of the test's own (`time_test_lock`, `time_test_unlock`; the Makefile renames them in `time.o`). Our `pthread_mutex_t` isn't glibc's, and glibc's functions must not be handed it.
- **clib checks complex numbers only where the compiler has them.** C11 makes them optional (`__STDC_NO_COMPLEX__`), and tcc has none; under tcc clib says `clib: complex numbers not checked: this compiler has none`, and checks the rest, the long double functions among them.

## Not done: format.c and float.c

Both use `unsigned __int128`: for `%a`, exact long double printing and reading, `strtold`. Making them build without it is a rewrite of their cores, with 128-bit arithmetic in two halves, or a smaller C library built by tcc. That is a choice of what the TCC test is to prove, so it is the user's. Until then `tcc64-test` stops at `format.c:201`, on every branch from the hex-float one on.

## Checked

- The cross tcc compiles `time.c` and `clib.c` without a word.
- **`make libc-test`:** `time: 2640843 checks of 15 time zones and 28 zone files, all the same as the host's`, with the lock renamed.
- **`boot64-test` and `aarch64-keys-test`:** `library: 221 checks, all passed`. clang has complex numbers, so they are checked.
- The full `make test64` is for the night, `tcc64-test` with the failure above.

## Testing note

| Do | You should see |
|---|---|
| `build/tcc/x86_64/cross/taaj-tcc -I libc/include -c libc/c/time.c` | no output |
| `make libc-test` | `time: ... all the same as the host's` |

Automated: `make libc-test` (in `make kernel64-test`); `boot64-test` and `aarch64-keys-test` (part of `make test64`).
