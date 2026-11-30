# C++: <filesystem>, std::random_device and wide characters

*Journal entry #246 · J40, the `libc` lane (TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by night, with quick checks only. The item: "libc++ `<filesystem>`, `random_device` (after J2), wide streams".*

## Why

Three parts of C++'s standard library were switched off when C++ came to TheTaaJ (entry 072), because the C library had nothing for them: directories, entropy and wide characters. It has all three now (the file protocol and `opendir`, J60 to J63; `arc4random`; J11's wide characters). C++ programs from elsewhere use `<filesystem>` to walk a tree, `std::random_device` to seed a generator, and `std::wstring` all over. Until now they did not compile here.

## What it is

**libc++** (`ports/llvm/taaj/__config_site`, `tools/build-cxx.sh`):
- `<filesystem>`, `std::random_device` and wide characters are on, and libc++'s sources for them are built: `random.cpp` and the six of `src/filesystem`.
- `std::random_device` takes its numbers from the C library's `arc4random`, as on the BSDs and macOS (one line in `__config`, by `__TAAJ__`), rather than from a file `/dev/urandom`.
- Time zones (`std::chrono::zoned_time`) stay off: libc++ wants a database of its own.

**The C library**, what libc++ asked for and did not find:

| Function | What it is |
|---|---|
| `wcscoll`, `wcsxfrm` | wide strings in the locale's order: in the C locale, TheTaaJ's only one, `wcscmp`'s |
| `swprintf`, `vswprintf`, `fwprintf`, `vfwprintf`, `wprintf`, `vwprintf` | `printf`'s family, wide: the format walked a conversion at a time; characters and strings done there, a width or precision counting characters; numbers printed by `snprintf`, whose text is ASCII |
| `%lc` and `%ls` in `printf` | C's wide character and wide string conversions, which it lacked: as UTF-8; a precision counts bytes and never cuts a character; a surrogate is refused (EILSEQ) |
| `fseeko`, `ftello` | `fseek` and `ftell` with an `off_t` (a `long` here) |
| `pathconf`, `fpathconf` | a file system's limits: the same for every one TheTaaJ has (`PATH_MAX`, `NAME_MAX`, one name a file, `PIPE_BUF` a stream message's data) |

## How it is held to what it should do

**`cxxfs`**, a new C++ program in `libc/programs`, run in `cxx64-test` and `aarch64-cxx-test` (`with files cxxfs`). It makes 35 checks. It is standard C++ only, and the same file built for the host with its own library (libstdc++) passes the same 35: that is the checks' own check.
- **`<filesystem>`:**
  - paths taken apart and put together, made normal and relative;
  - directories made several at once;
  - a file written with `ofstream` and its size;
  - a copy, a rename, a file made shorter, a time;
  - `directory_iterator` and `recursive_directory_iterator`;
  - a missing file as an error code and as `filesystem_error` with its path;
  - `remove_all`, counted.
- **`std::random_device`:** different numbers; a die thrown 600 times with it shows every face and no other; a generator seeded from it.
- **Wide characters:**
  - `std::wstring`;
  - wide string streams, written and read;
  - `to_wstring`, `stoi` and `stod` of wide text;
  - a `std::wregex`;
  - a wide file stream, whose bytes are read back narrow.

**libc-test on TheTaaJ** (`conformance64-test`, `aarch64-conformance-test`): three tests that did not build now build and pass on both CPUs:
- `functional/swprintf`, which first failed. A precision on `%s` must count wide characters, and the first version, which printed narrow and made the text wide after, counted bytes. So the wide family now walks its format itself.
- `functional/fdopen`.
- `regression/ftello-unflushed-append`, which found an old bug of `ftell`'s as well. A stream opened `"a"` with `fdopen` did not append, and `ftell` on an append stream with bytes waiting counted from where the descriptor was, not from the end. Both are fixed.

x86_64 is at 71.4% (from 70.6%), AArch64 at 70.2%. `tools/conformance-*.txt`, the baselines, now hold these.

**`make libc-test`:**
- `format`: 4154 checks (7 new). `%ls` and `%lc` in ASCII as the host's `printf`. Past ASCII, where the host's C locale cannot say, by hand: UTF-8, a precision that will not cut `€`, a surrogate refused.
- `stdio`: 132 checks (6 new: `fseeko` and `ftello`; `ftell` while appending, before and after a flush).
- `wide`: 15 checks, new (`wide_test.c`): the wide printf family against the host's `swprintf` in its UTF-8 locale - numbers, `%s` and `%ls` with widths and precisions past ASCII, `%lc`, `*`, too little room.

## Checked

- **libc++** builds with all three, on both CPUs.
- **`make libc-test`:** every part passes (`format: 4154 checks`, `stdio: 132 checks`, `wide: 15 checks`).
- **`conformance64-test` and `aarch64-conformance-test`:** pass, three tests more than before passing on each.
- **`cxxfs` on the host:** `c++ files: 35 checks, all passed`.
- **`make cxx64-test` and `aarch64-cxx-test`:** both pass; on each CPU `c++ files: 35 checks, all passed`, beside cxxlib's 66.
- The full `make test64` is for the night. LLVM's port (`clang64-test`, `llvm64-test`) is rebuilt against the new libc++ there.

## Not done

- **Time zones** in `<chrono>`.
- **`pathconf`** answers the same for every path: TheTaaJ's file systems do not differ in these yet. TaajFS's names are shorter than `NAME_MAX` (27 bytes), and the service says so when one is too long.
- `std::filesystem` has no links to follow or make: TheTaaJ has none. Its permissions functions are not checked.

## Testing note

| Do | You should see |
|---|---|
| `make cxx64-test` | `cxx64-test passed`; in its log, `c++ files: 35 checks, all passed` |
| `make libc-test` | `format: 4154 checks, all the same as the host's printf`, `stdio: 132 checks, all passed`, `wide: 15 checks, all the same as the host's swprintf` |
| In TheTaaJ's shell: `with files cxxfs` | `c++ files: 35 checks, all passed` |

Automated: `cxx64-test` and `aarch64-cxx-test` (part of `make test64`); `make libc-test`.
