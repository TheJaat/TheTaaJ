# Regular expressions and iconv

*Journal entry #212 · J86's second part (the `libc` lane, TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The item: "The missing headers: `regex`, `iconv`, …". This part is `regex.h` and `iconv.h`. J86 stays open for `threads.h`, `complex.h`, `ftw`, `wordexp`, `syslog` and `sys/ioctl.h`.*

## Why these two

`regex.h` is what grep, sed, awk, `expr` and every port with a search box use. `iconv.h` is how a program reads text that isn't UTF-8, or writes UTF-16 for a file format that wants it. A port that uses either didn't build.

## What it is

- **musl's regex** (`libc/c/musl`): `regcomp`, `regexec`, `regerror` and `regfree`, the TRE engine by Ville Laurikari, as musl has it.
  - Basic and extended syntax, `REG_ICASE`, `REG_NEWLINE` and `REG_NOSUB`, back-references in basic syntax, and character classes.
  - Matching is on wide characters, so a pattern and a string in UTF-8 match by character once `setlocale` has chosen UTF-8 (J87).
- **musl's iconv**:
  - UTF-8, UTF-16 and UTF-32 in either byte order (and with a byte-order mark);
  - Latin-1 and the other ISO 8859 parts, Windows' code pages and KOI8;
  - Shift_JIS, EUC-JP, ISO-2022-JP, GB18030, GBK, GB2312, Big5 (with HKSCS) and EUC-KR.
  
  The tables are about 400 KiB of source, and only a program that calls `iconv_open` links them.
- **The headers** are musl's, with `size_t` from `<stddef.h>` and `regoff_t` a `long`, where musl takes both from its own internal headers. `limits.h` gains `CHARCLASS_NAME_MAX` and `RE_DUP_MAX`.

## One change to musl's code

musl's iconv switches the thread's locale to UTF-8 while it converts, so that `mbrtowc` and `wctomb` read and write UTF-8 whatever the program chose. TheTaaJ has one LC_CTYPE for the whole program (J87), and switching that would change it under every other thread.

So iconv calls `utf8_mbrtowc.c` and `utf8_wcrtomb.c`, TheTaaJ's own: musl's `mbrtowc.c` and `wcrtomb.c` compiled again under other names, with the locale fixed at UTF-8. It changes no locale, for any thread. (A first version had a thread-local flag for iconv's thread; tcc's AArch64 linker cannot place a thread-local, so the AArch64 TCC test failed.) The change to `iconv.c` is in its two `#define`s, listed in `libc/c/musl/UPSTREAM` with the other changes. The rest is unchanged, but for `tre.h` including `musl.h` for `hidden`, and `regerror` taking its messages as they are (`LCTRANS_CUR`: no translations).

musl's style trips four of clang's warnings (missing braces in the tables; `&` in `|`, `&&` in `||`, an index added to a string); those are off for `musl/` files only, as two were already.

## Checked

- **`with files clib`:** 6 new checks for regex, the same as glibc gives (run against the host's first):
  - an extended pattern with two groups, and where `regexec` says each matched;
  - no match;
  - a basic pattern with `\(` `\)` and anchors;
  - `REG_ICASE`;
  - an open parenthesis refused with `REG_EPAREN` and a message.
- **iconv is checked by libc-test, not clib.** Its checks were written and passed against glibc: UTF-8 to UTF-16LE, Latin-1 to UTF-8, EILSEQ at a byte that isn't UTF-8, EINVAL for an unknown encoding. But they linked iconv's 200 KiB of tables into clib, and the boot tests' 4 MiB disk was full before their session ended. `functional/iconv_open` and `regression/iconv-roundtrips` pass on both CPUs instead.
- **`boot64-test` and `aarch64-keys-test`:** clib's checks, on both CPUs.
- **`make conformance64-test` and `make aarch64-conformance-test`:** the table below. The baselines are updated.
- The full `make test64` is for the night.

## The numbers

libc-test, before (J32 to K26) and now:

| | x86_64 | AArch64 |
|---|---|---|
| Before | 280 of 419, 66.8% | 275, 65.6% |
| **Now** | **290, 69.2%** | **285, 68.0%** |

## Not done

- **Two back-reference cases fail:** `regression/regexec-backref` and `regression/regex-backref-oob`. `\(.\{1,3\}\)\1` doesn't match "foo", and `\(a\|b\|..*\)_\1\(.\)\2` doesn't match its UTF-8 text. Both give "no match", with no crash and no wrong offsets. That's TRE's back-reference matcher as musl 1.2.5 ships it; libc-test wrote these cases against it. Fixing it means TRE's backtracking matcher itself: an item of its own.
- **The boot tests' disk is nearly full:** 9 blocks of 1024 were left at the end of `boot64-test`. The next entry makes it bigger.

## Testing note

| Do | You should see |
|---|---|
| `with files clib` | `library: N checks, all passed`, regex among them |
| A C program: `regcomp(&re, "([a-z]+)-([0-9]+)", REG_EXTENDED)`, then `regexec` on `"id: abc-123."` | 0; the match from 4 to 11, the groups 4-7 and 8-11 |
| `iconv_open("UTF-8", "ISO-8859-1")`, then `"caf\xe9"` through it | `café` in UTF-8, 5 bytes |
| `make conformance64-test` | 290 of 419, 69.2% |

Automated: clib in `boot64-test` and `aarch64-keys-test`; `make conformance64-test` and `make aarch64-conformance-test` (all part of `make test64`).
