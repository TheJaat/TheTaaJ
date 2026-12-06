# NASM on TheTaaJ: the BIOS loader's assembler runs there

*Journal entry #334 · J23 (Era 9's R5, the assembler half), in a branch (`ports-nasm`) stacked on `ports-zlib`. Written on TheJat-WSL/ci, the night of 2026-12-04, the user asleep: TheJat-VM's lane, taken on at the user's word ("plan and do all the TheJat-VM workitems now").*

## Why

Era 9 ends with TheTaaJ building itself (R6). The BIOS loader is written for NASM, and NASM did not run on TheTaaJ (Era 9's table: "neither runs on TheTaaJ"). Its C half moved to clang on MaK-WSL's `boot-secure` (entry 259); this is the other half. NASM is portable C with no dependencies but zlib, so it is a port, not a rewrite.

## What it is

- **`ports/nasm`**: NASM 3.01, the release's C as it is, the same version as the host's. That includes the files the release generates with Perl (the instruction tables, the token hashes, the standard macros), so nothing but a C compiler is needed. `UPSTREAM` says where it came from (URL, sha256, commit) and what was left out: configure, the Perl generators, NASM's own copy of zlib, the docs and tests.
- **`ports/nasm/config/config.h`, by hand**: what NASM's `./configure` would find. It covers the headers and functions TheTaaJ's C library has, the compiler's built-ins and attributes, and ends with `unconfig.h` as configure's own does. Anything TheTaaJ lacks is left out, so NASM uses its own: `mmap` (it reads the file whole), `strlcpy`, `strrchrnul`, `mempcpy`, `canonicalize_file_name`. One file serves every build: the host's is compiled in POSIX mode (`_XOPEN_SOURCE=700`), so glibc's extras (`htole16` ...) are not seen and do not contradict it.
- **`tools/build-nasm.sh`** builds `nasm` and `ndisasm` for x86_64, AArch64 or the host:
  - with TheTaaJ's flags, `-Werror` kept: only NASM's own two harmless warnings are named off;
  - into a `libnasm.a`, as upstream does, so ndisasm takes only what it uses;
  - linked with that CPU's `libc.a` and `ports/zlib`'s `libz.a`;
  - again only for what changed, and wholly again when the flags change.

  `make nasm64`, `nasm-aarch64`, `nasm-host`.
- **`nasm64-test`, `aarch64-nasm-test`** (`kernel64/scripts/nasm-test.sh`): the disk has `/bin/nasm`, `/bin/ndisasm`, and the BIOS loader's `.asm` and `.inc` files at their own paths under `/bl`. TheTaaJ's shell sources `/bl/assemble`, the loader Makefiles' own command lines, which make:
  - `stage1.bin` and its listing, `mbr.bin` and `diskboot.bin` (`-f bin`);
  - `stage2.o` and `longmode.o` (`-f elf32`);
  - `mbr.bin` taken apart by ndisasm.

  Then `nasm bad.asm` must say where the mistake is, and exit 1. On the host, the same script runs with `nasm-host`, and **all seven files must be byte for byte the same** (the listing but for the clock's macros). On AArch64 this is an x86 assembler running on an Arm machine.
- **The run disks** have `nasm` and `ndisasm`.
- **Their manifests** (K105): `nasm` uses files (it writes the object and listing), as `tcc` does; `ndisasm` only reads them (`files.look`), as `cat` does.
- **The C library, three gaps closed** (found by compiling and running NASM):
  - `time_t` and `clock_t` in `sys/types.h`, as POSIX asks. The same lines as `llvm-23b`, so the two branches merge cleanly whichever is first.
  - `FILENAME_MAX` and `FOPEN_MAX` in `stdio.h`, as C asks (4096, PATH_MAX; 32, OPEN_MAX), with `clib` asserting both at compile time.
  - `fopen`'s mode letters after the first, as glibc and musl take them: `t` (text, the same as binary here), `m` (glibc's hint that the file may be mapped) and `e` (close-on-exec, POSIX 2024). Any other letter is still EINVAL. `clib` and stdio's host tests check all three.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The configuration | `config.h` written by hand from `config.h.in`, each line something both C libraries have | Running NASM's `configure` against TheTaaJ's libc: a downloaded script run on the machine (this session's guard refused it, rightly), and its answers would change with whatever the host happened to have |
| What to compare with | The same NASM sources built for the host (`nasm-host`) | The host's `/usr/bin/nasm`: here it is 3.01 too, and the loader's own build matches byte for byte; but a machine with NASM 2.16 (the clean-build image's) would fail the test for a reason that is not TheTaaJ's |
| zlib | `ports/zlib`, already built for each CPU | NASM's bundled copy: a second zlib in the tree |
| `-Werror` | Kept, with NASM's own two warnings named | `-w`: it would also hide a function the C library does not declare, which is exactly what a port must find |
| The test's input | The real BIOS loader's sources, read from the bootloader checkout | A test file of our own: it would not show that the loader can be built on TheTaaJ, which is the point (R6) |

## Bugs

- **Two real gaps in the C library**, each a compile error in NASM:
  - `time_t` was only in `time.h`: POSIX puts it in `sys/types.h` too, and NASM's headers rely on that;
  - `FILENAME_MAX` and `FOPEN_MAX` were missing from `stdio.h`, though C requires them.
- **Mine, on the way**:
  - `-DZ_HAVE_UNISTD_H` on the command line redefined what `zconf.h` defines itself once `HAVE_UNISTD_H` is set (a warning, found by building once without `-w`). Gone: the config says it, as zlib's own build does.
  - ndisasm first linked every object, and failed on the assembler's globals. It is now linked from `libnasm.a`, as upstream does.
- **nasm could not write on TheTaaJ**: the first boot's nasm said "unable to open output file `stage1.bin'". A program is given the files only by its manifest, or by `with files`, and nasm had no manifest. It has one now, like tcc's. The host tests could not show this: there, every program can write.
- **NASM opens its sources `"rt"`**, and TheTaaJ's `fopen` refused every letter it did not know: "unable to open input file ... not a valid argument" on the second boot. glibc and musl take `t` and pass over it. A port that runs on both should run here.
- **The listing differs by the clock**: with `-Lm`, a listing shows NASM's own macros, `__?TIME?__` and `__?POSIX_TIME?__` among them, and NASM has no `SOURCE_DATE_EPOCH`. The third boot's `stage1.lst` differed from the host's in those five lines and nowhere else, on both CPUs. The test now leaves the clock's lines out of the listing's comparison, and checks they are there; the code itself is compared whole.
- **The host's glibc says more than TheTaaJ's libc** (`htole16` and the like): a config.h true for one was false for the other. Fixed by compiling the host build in POSIX mode, not by two configurations.

## How I checked it

- **On the host**:
  - `nasm-host` built from `ports/nasm`, run on the loader's sources with its Makefiles' flags. All five outputs and stage1's listing are byte for byte the host's NASM 3.01's, and the same as the loader's own build (`bootloader/build/stage1/*.bin`). `bad.asm`: the error, exit 1, no output left.
  - `nasm` and `ndisasm` built for x86_64 and AArch64 with `-Werror`: linked with nothing missing.
  - `clib.c` compiled by clang, both CPUs, and by tcc, with the new assertions.
- **Boot**: `make nasm64-test aarch64-nasm-test`, then `make test64`.

## Not done

- **Building the BIOS loader on TheTaaJ end to end** (assemble, compile its C with clang, link, put the image together): that is R6 (J25), with clang 23 on TheTaaJ (J14). This entry gives it the assembler and shows that the assembler's output is right.
- **ndisasm for 32- and 64-bit code** is in the program; the test takes apart only the 16-bit MBR.

## What I learned

A hand-written configuration is a list of claims about a C library, and the build tells you when one is false: a header that does not declare what config.h says it does fails at compile time. Keeping one config for TheTaaJ and the host meant the host had to be asked to be as strict as TheTaaJ, which is the right way round.

## Testing note

Start: `make run64` (the run disk has nasm and ndisasm)

| Type | You should see |
|---|---|
| `nasm -v` | `NASM version 3.01 compiled on ...` |
| `nasm -hf` | NASM's help, and its output formats (bin, elf32, elf64, ...) |

Automated: `make nasm64-test aarch64-nasm-test` (`nasm on TheTaaJ (x86_64) assembled the BIOS loader: all 7 files byte for byte as on the host`).
