# tcc builds the C library again

*Journal entry #223 · a fix for the TCC tests (the `libc` lane, run from TheJat-WSL). Written by day, with quick checks only. No item. Found by night-test rehearsal: `tcc64-test` and `libmake64-test` failed from the hex-float branch on, and the night would have stopped there.*

## What was wrong

TheTaaJ builds its own C library with tcc: `libc/build.taaj` in `tcc64-test`, `libc/c/Makefile.taaj` in `libmake64-test`. Then it links every C program with that library, and holds what it built to the bytes the same tcc writes on the host. Five things had broken it:

1. **`format.c` and `float.c` used `unsigned __int128`**, for `%a`, exact long double printing, and hexadecimal and long double reading (J33). tcc has no 128-bit integers.
2. **The library tcc builds lacked what programs now call.** `tools/build-tcc.sh` makes the Rust half (`libc-rust.o`) from every archive member that isn't "one of libc/c's objects", and took that to mean every file in libc/c and libc/c/libm. So C files tcc is never given (threads.c, syslog.c, ioctl.c, the libm files since J34) were in neither half, and clib, which calls them now, did not link.
3. **The Rust half could not link at all on the PC.** Since J86's complex.h, libc.a kept compiler-builtins' complex multiplication (`tools/thin-archive.py` keeps what something calls). That member also holds AArch64's quad multiplication, which calls `__addtf3`, `__multf3` and others the PC does not have. A normal link never takes that part; the TCC test links the Rust half whole: `unresolved reference to '__multf3'`.

4. **On AArch64, tcc's linker could not place two thread-locals.** Both came with J86: iconv's per-thread UTF-8 switch (`__taaj_utf8_here`, read by every multibyte function) and ftw's callback (`ftw_fn`). clang reaches them with AArch64's thread-local relocations (541, 542, 551), and tcc says `Unknown relocation type for got`.

5. **clib's new long double constants were decimal** (`0.693147…L`, `1e-18L`). tcc reads one with the long double of the machine it runs on, so the cross compiler on the host (80 bits) wrote other bytes than tcc on AArch64 (128), and `aarch64-tcc-test` failed: `clib.o, written by tcc on TheTaaJ, is not what the same tcc on the host writes`. clib already says so of `1e300L`.

## What it is now

1. **`libc/c/u128.h`**: a 128-bit unsigned number, `unsigned __int128` where the compiler has it, two 64-bit halves where it does not. It has the operations format.c and float.c use: shifts, or, comparison, increment, bit tests, the highest bit, and division by a 32-bit number. Each written twice, the two agreeing. format.c and float.c use it everywhere they used `__int128`.
2. **`build-tcc.sh`: libc's C objects are the ones `build.taaj` compiles with tcc.** Every other member rides in `libc-rust.o` as clang built it, as musl's files already did, so the library tcc builds has everything a program asks of it. `tcc-test.sh` expects the libm objects build.taaj names, not every file in libm.
3. **`complex_ops.c` has float's and double's complex multiplication too** (`__mulsc3`, `__muldc3`; the same Annex G template as its division). With libc defining them, the compiler-builtins member is left out of libc.a again.
4. **No thread-locals in the C library.**
   - iconv calls `utf8_mbrtowc.c` and `utf8_wcrtomb.c`, TheTaaJ's own: musl's `mbrtowc.c` and `wcrtomb.c` compiled again under other names, with the locale fixed at UTF-8. It changes no locale, for any thread, as musl's switch did for its own.
   - ftw calls nftw's walk with the program's three-argument function, each function called with its own type (`__taaj_ftw` in `nftw.c`).
   - `locale.c` and `locale_impl.h` are as they were before J86.
5. **The TCC and libmake tests' disks are 32 MiB, from 16.** Each holds two libraries and every program twice, and `libc-rust.o` is now 1.4 MiB. `libc-make-test.sh`, like `tcc-test.sh`, expects the objects `build.taaj` names.
6. **clib's constants are hexadecimal**: the x87's nearest to ln 2, e, π and √2, exact in both long doubles, and the tolerances powers of two.

## Checked

- **`make libc-test`:**
  - `format: 4147 checks` and `strtold: 76052 checks, all the same as the host's`, twice each: as built, and with `-DTAAJ_NO_INT128`, the halves tcc gets, both against glibc;
  - `complex: 1371366 checks, all the same as compiler-rt's`, multiplication now among them.
- The cross tcc compiles format.c and float.c.
- **`tcc64-test`:** passes. tcc on TheTaaJ builds the library, and clib built with it: `library: 206 checks, all passed`, both times.
- **`libmake64-test`, `aarch64-tcc-test` and `aarch64-libmake-test`:** pass. make builds the library with tcc, on both CPUs, and tcc on AArch64 writes the bytes the host's cross tcc writes.
- **`boot64-test` and `aarch64-keys-test`:** `library: 221 checks, all passed`.
- **`make conformance64-test` and `make aarch64-conformance-test`:** every result as before (70.6% and 69.5%), the iconv tests among them with iconv's new UTF-8 functions.
- The full `make test64` is for the night.

## Testing note

| Do | You should see |
|---|---|
| `make tcc64-test` | `tcc64-test passed` |
| `make libc-test` | `format: 4147 checks ...` and `strtold: 76052 checks ...`, each twice |
| `build/tcc/x86_64/cross/taaj-tcc -I libc/include -c libc/c/format.c` | no output |

Automated: `make libc-test` (in `make kernel64-test`); `tcc64-test`, `libmake64-test` and their AArch64 twins (part of `make test64`).
