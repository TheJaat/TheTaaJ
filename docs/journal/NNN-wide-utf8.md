# Wide characters and a UTF-8 locale

*Journal entry #NNN · J11 and J87 (the `libc` lane, TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The items: J11, "wide characters: `wchar_t` functions, `mbrtowc`, `wcrtomb` in UTF-8"; J87, "a UTF-8 locale: `setlocale` takes `C.UTF-8`, `mbrtowc` and the wide functions done properly". They came together: the first try at J11 alone showed that UTF-8 cannot simply be always on.*

## The numbers

libc-test, before (J86's first part) and now:

| | x86_64 | AArch64 |
|---|---|---|
| Before | 266 of 419, 63.5% | 261, 62.3% |
| **Now** | **277, 66.1%** | **272, 64.9%** |

Passing now, on both CPUs:
- `api/wctype`;
- `functional/mbc`, `clocale_mbfuncs`, `wcsstr`, `wcstol`, `strtol`;
- `regression/fgetwc-buffering`, `iswspace-null`, `mbsrtowcs-overflow`, `wcsncpy-read-overflow`, `wcsstr-false-negative`.

Nothing that passed before fails.

## What it is

- **Wide characters, musl's** (`libc/c/musl`, from the same 1.2.5):
  - **the conversions:** `mbrtowc`, `wcrtomb`, `mbsrtowcs`, `wcsrtombs` and their `n` forms, `mbtowc`, `wctomb`, `mblen`, `mbstowcs`, `wcstombs`, `btowc`, `wctob`, `mbsinit`, and C11's `mbrtoc16`, `c16rtomb`, `mbrtoc32`, `c32rtomb`;
  - **the character classes and cases** (`wctype.h`): `iswalpha` and the rest, `towlower`, `towupper`, `wctype` and `wctrans` by name, with Unicode's tables (`alpha.h`, `casemap.h` ...), and `wcwidth` and `wcswidth` (columns on a terminal);
  - **the wide string functions:** `wcslen` to `wmemset`, 27 of them.
- **TheTaaJ's own** (`libc/c/wide.c`):
  - **`wcstol` and the rest, and `wcstod` and its two siblings.** The wide text's leading ASCII goes to the narrow function, and the end it gives is mapped back. Every character those functions accept is ASCII, so the answer is the same. musl's versions sit on its stdio's insides, which TheTaaJ's stdio does not have.
  - **The wide I/O:** `fgetwc` and `fputwc` and their kin, `ungetwc`, `fgetws`, `fputws`, `fwide`. UTF-8 in the stream, a character decoded a byte at a time, through the stream's own `getc` and `putc`.
- **The locale (J87):**
  - **A program starts in "C",** as C says. There a byte is a character: `MB_CUR_MAX` is 1, and a byte above 0x7f becomes the code unit musl gives it (0xdf80 and up), and back again.
  - **`setlocale(LC_CTYPE or LC_ALL, ...)` with any UTF-8 name** ("C.UTF-8", "en_US.utf8" ...) makes the text UTF-8: `MB_CUR_MAX` is 4, and `nl_langinfo(CODESET)` says "UTF-8".
  - **`""` asks the environment** (`LC_ALL`, the part's own variable, `LANG`) and, as musl does, is C.UTF-8 when none is set.
  - **Other languages:** a name TheTaaJ has no language for (`fr_FR`) is refused.
  - **One switch for the whole program,** read by musl's code through `locale_impl.h`. `MB_CUR_MAX` is now `__ctype_get_mb_cur_max()`, as in musl.
- **Headers:** `wchar.h` in full, a new `wctype.h`, `uchar.h`'s functions, `locale_t` in `locale.h` (POSIX 2008), and the `_l` forms that take one (they ignore it: there is one locale).

## Found on the way

- **"Always UTF-8" was wrong.** The first build made all text UTF-8 and `MB_CUR_MAX` 4 from the start. libc-test's `clocale_mbfuncs` said no: in "C", where every program starts, `MB_CUR_MAX` must be 1, and every byte must convert. And `mbc` and `fgetwc-buffering` could not find a UTF-8 locale to switch to. Both point to J87, which followed.
- **`strtol` with a bad base** (`strtol("123", &end, 37)`) left `end` unset; C says it points at the start. Fixed in `strtol` and `strtoul`, so in `wcstol` and the rest too. J89 found it first.
- **`clib`'s own check** said `setlocale(LC_ALL, "")` is "C". It is C.UTF-8 now, so the check now says that, sets "C" back, and still sees `fr_FR` refused.
- **libc++** was built when `MB_CUR_MAX` was the constant 1. Its library keeps that, which is the "C" locale's value; a rebuild will call the function.

## Found by the night test: libc++ did not build

libc++'s TheTaaJ case (`ports/llvm/libcxx/include/__locale`) took the fallbacks for a C library with no locales: a `locale_t` of its own (`void *`) and inline `iswalpha_l` and the rest. With the library's own, `cxa_demangle.cpp` stopped at `typedef redefinition with different types ('void *' vs 'struct __locale_struct *')`. Now `__nop_locale_mgmt.h` and `__posix_l_fallback.h` leave out, under `__TAAJ__`, what the library has: `locale_t` and the wide `_l` functions. The rest (`newlocale`, the narrow `_l` functions, `strcoll_l`) are still libc++'s fallbacks. `make cxx64 cxx-aarch64` build, and `make cxx64-test` passes: `cxxlib's 66 checks passed`.

## Not done

- **Wide printf and scanf** (`swprintf`, `fwprintf`, `vfwscanf`...): `functional/swprintf` and `fwscanf` still don't build. They are printf's format machine over wide text, a piece of work of their own.
- **Per-thread locales** (`newlocale`, `uselocale`): `regression/uselocale-0` still needs them.
- **`wcsftime`, `wcscoll`, `wcsxfrm`.**

## In other lanes' files

`Makefile`: `wide`, the new musl files, and `-Wno-unused-parameter` for `musl/`. `libc/programs/clib.c`'s locale check.

## Checked

- `make libc-test`.
- `make conformance64-test` and `make aarch64-conformance-test`: the table above, nothing worse. The baselines are updated.
- `boot64-test` and `aarch64-keys-test`, with `clib`'s new locale check.
- The full `make test64` is for the night.

## Testing note

| Do | You should see |
|---|---|
| A C program: `setlocale(LC_ALL, "");` then `mbrtowc` on "é" (2 bytes) | 2 bytes read, the character 0xe9 |
| The same without `setlocale` | 1 byte read, the code unit 0xdfc3 ("C" is one byte a character) |
| `make conformance64-test` | 277 of 419, 66.1% |

Automated: `make conformance64-test` and `make aarch64-conformance-test` (both part of `make test64`); `clib` in `boot64-test`.
