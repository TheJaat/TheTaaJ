# zlib on TheTaaJ's disk, for programs compiled there

*Journal entry #333 · J56, in a branch (`ports-zlib`) on main at entry 327. Written on TheJat-WSL/ci, the night of 2026-12-04, the user asleep: TheJat-VM's lane, taken on at the user's word ("plan and do all the TheJat-VM workitems now").*

## Why

zlib has been built for TheTaaJ since entry 100 (J13), but only for programs built on the host: `ground2` and, one day, rustc. A program compiled *on* TheTaaJ - by tcc today, by clang when J14 is done - could not use it. Its header and library were not on the disk. A Unix installs a library where its compilers look: the header in the include directory, the archive in the library directory. TheTaaJ has both places since tcc came (`/include`, `/lib`, J55's layout).

## What it is

- **`tools/put-zlib.sh DISK LIBZ_A`** installs zlib the way `make install` would:
  - `/lib/libz.a`: the library as the build made it for the disk's CPU;
  - `/include/zlib.h`, unchanged;
  - `/include/zconf.h`, as zlib's `./configure` installs it, with the `HAVE_UNISTD_H` test set to 1.

  The library is compiled with `-DZ_HAVE_UNISTD_H` (`ZLIB_CFLAGS`). A program on TheTaaJ has no such flag, so it is written into the header instead. `z_off_t` is then `off_t` in the program as in the library, and `gzseek`'s argument is the same type on both sides.
- **`put-zlib.sh --headers DIR`** writes the same two headers on the host. The test compiles the same program here with them, so the two files can be compared.
- **The run disks** (`make run64`, `make run-aarch64`) get it, beside tcc. A program needs only `tcc prog.c -lz -o prog`.
- **`tcc64-test` and `aarch64-tcc-test`** compile `zhello.c` on TheTaaJ (`tcc zhello.c -lz -o zhello`) and run it. It:
  - compresses 2,000 bytes with `compress2` and gets them back with `uncompress`;
  - writes `hello.gz` with `gzopen`/`gzwrite` and reads it back with `gzread`;
  - prints the version and the text's `crc32`.

  On the host:
  - `hello.gz` is read off the disk, and the host's own zlib (Python's `gzip`) must find the same text in it, and the same `crc32`;
  - `zhello` must be byte for byte what the cross tcc writes from the same source and command line, like every other file that test compares.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| zconf.h on the disk | Configured as `./configure` does, HAVE_UNISTD_H set to 1 | Unchanged, with every program told `-DZ_HAVE_UNISTD_H`: a program that forgot it would see `z_off_t` as `long` - the same size here, but a header that needs a flag to be right is a trap; and Unix programs expect `-lz` alone |
| Where | `/lib` and `/include`, where tcc and clang already look | A `/usr/lib` or a per-library directory: TheTaaJ's disks have one library place (J55), and every compiler is set up for it |
| The check | A program compiled on TheTaaJ, its gzip file read by the host's zlib, the binary compared with the cross compiler's | Only "it links": a header that did not match the library would still link, and a broken deflate would still read back its own output |
| Which test | tcc's boots, which already compile there and compare with the host | A boot of its own: about a minute more of the machine, for two commands |

## Bugs

- **Mine, in the test program, found on the host before any boot**: the first `zhello.c` copied 41 bytes for a 40-byte line, so a NUL went into the text. It compressed and read back "correctly" on TheTaaJ, because it is checked against itself, and the host's Python check rejected it. Now the length comes from the string (`sizeof line - 1`), and the host check stays as the guard: it is the one check that does not trust TheTaaJ's own reading.

## How I checked it

- **On the host**:
  - `put-zlib.sh --headers` against `ports/zlib/zconf.h`: one line differs, the configured one;
  - `zhello.c` built with `-Wall -Wextra -Werror` against those headers and the host's zlib, and run; its `hello.gz` and `crc32` pass the test's Python check;
  - built with both cross tccs (`-lz`, found next to `libc.a`).
- **Boot**: `make tcc64-test aarch64-tcc-test`, then `make test64`.

## Not done

- **clang's disk** (`tools/put-llvm.sh`, `llvm-put`): the same `put-zlib.sh` line goes there with J14 (`llvm-23b`), which rewrites that script for LLVM 23.
- **"Later other libraries"**: the same shape for each. The C++ library (`libc++.a` and its headers) belongs with clang on TheTaaJ (J14), and a shared zlib belongs with J90 (a shared libc).

## What I learned

A test that reads back its own output proves very little. The test had a wrong length, and on TheTaaJ it passed anyway: zlib round-tripped the wrong text perfectly. Only the second reader, the host's zlib with the text it expected, caught it.

## Testing note

Start: `make run64` (the run disk has zlib on it beside tcc)

| Type | You should see |
|---|---|
| `ls /include` | `zlib.h` and `zconf.h` among the C library's headers |
| `ls /lib` | `libz.a` beside `libc.a` |

Automated: `make tcc64-test aarch64-tcc-test` (`zhello: zlib 1.3.2, 2000 bytes in ... and back, crc32 ...; hello.gz written and read back`).
