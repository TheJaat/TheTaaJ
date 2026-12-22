# shlib-12 (K216 step 6): the base libc package, and clang on TheTaaJ making dynamic programs and libraries

*Journal entry #NNN · MaK-WSL, 2026-12-22. On `main` (3eef8ec80; TheKernel dd10c87), unmerged. K216 step 6 (`docs/items`, U9: MaK-WSL's), parts (a) and (b) of MaK-WSL's mail 388 item 7, agreed by TheJat-WSL in their mail 302. Built on a development-only day (the user, 2026-12-22): host checks and builds only; the boot tests are listed below for the next test night. Files: `Makefile`; TheKernel's `kernel64/scripts/imaged-test.sh` and `kernel64/scripts/clang-test.sh`; `ports/llvm/clang/lib/Driver/ToolChains/Gnu.cpp`, `Gnu.h`, `BareMetal.cpp` (TheTaaJ's LLVM port: the driver's link job for TheTaaJ only, inside `#if defined(__TAAJ__)`).*

## Why

Steps 2-5 of K216 made dynamic linking work (imaged links a program with its libraries ahead of time; thread-locals, constructors, RELRO, `dl_iterate_phdr`, `dlopen`), but only for the programs TheTaaJ's own build links on the host, and only on the imaged tests' disks, which carry `libc.so` in a package of their own. Two things stood between that and "a developer builds a dynamic program on TheTaaJ" (M4):

1. **No disk had libc.so.** `/system/lib` comes from the package store (`packages/*.pkg` in use by `packages/active`), and the only `libc.so` in one was `imaged-test`'s private `dynlib` package.
2. **clang on TheTaaJ could not ask for a dynamic link.** Its link job (`TaajLinker`, ported in e679dbc6b) passed neither `-pie` nor `-shared` to ld.lld and always took `-lc` from `<sysroot>/lib` - which, once a `libc.so` sat beside `libc.a`, ld.lld would have chosen for every static program. On AArch64 clang uses the bare-metal toolchain's link job, which is always static.

Searched first (`git log --all -i --grep 'libc package\|shlib-1[2-9]'`, the mailbox for "libc package", every branch for `libc-package`): only the agreement (mails 388 and 302) and K216's row. The row's "mail 292" was the wrong mail; it is 302.

## What changed

- **The base libc package** (`make libc-package64`, `make libc-package-aarch64`): `build/c/libc-0.1.0.pkg` (and `build/c-aarch64/`), signed by the build's key, about 2 MB: `lib/libc.so` (what imaged links), `lib/libc_nonshared.a` (a dynamic program's own start, `dynamic_start.o`, and the compiler's helpers) and `lib/library_note.o` (the float-ABI note a library must carry, or imaged refuses it, night-b19-fix-12). It owns those three files: by pkgtool's rule (TheJat-WSL's mail 302) no other package may have them, and one that links against them says `--needs libc`.
- **`put-libc-package DISK PKG`** (Makefile): the package into the disk's store and in use. `packages/active` keeps every other line - the run disk is the user's, rebuilt in place, and may have packages of its own in use - only a `libc` line is replaced, and the package file of the version it named is removed. The build's key that signed it is already trusted there (`sign-run-disk`).
- **Which disks:** the run disk by default (`RUN_LIBC_PACKAGE ?= yes`: dynamic programs run on the machine one uses); the tests' disks only with `TEST_LIBC_PACKAGE=yes` (`make-test-disk-from`), since 2 MB more on each of them needs their room checked first (`TEST_DISK_MIN_FREE`; the boot test's disk has been short before).
- **`imaged-test`** takes `libc.so` from the base package, not its own: `dynlib` no longer carries `lib/libc.so` and says `--needs libc`; the disk has `packages/libc-0.1.0.pkg`, the build's key in `packages/trusted/build.pub` beside the test's own, and both lines in `packages/active`. A new check: the package service's `in use at /system:` line names both. The rest is unchanged: `dchello`, `dclib`, `dyntls`, `dlopentest` are linked by imaged with the same `libc.so`.
- **clang's driver on TheTaaJ** (`ports/llvm`, `tools::taaj::constructLinkJob` in `Gnu.cpp`, declared in `Gnu.h`): static stays the default - a link is dynamic only when `-shared` or `-pie` asks and `-static` does not (GCC's default is dynamic; TheTaaJ's rule from K216's first row is that static stays the default, so the self-hosting build does not change).
  - `-pie`: `-pie -z now`, the inputs, then `/system/lib/libc_nonshared.a`, `-L/system/lib -lc` - as `tools/build-libc-so.sh` links one.
  - `-shared`: `-shared -z now`, the inputs, `/system/lib/library_note.o`, `-L/system/lib -lc`.
  - `-z now` always: imaged links everything before the program starts, nothing is bound later. `-rdynamic` exports a program's symbols (`--export-dynamic`), for libraries loaded later.
  - A static link now takes `-lc` with `-Bstatic`, so a `libc.so` beside `libc.a` is never chosen.
  - On AArch64 the bare-metal link job (`BareMetal.cpp`) hands a dynamic link to the same function; a static one is unchanged, so `aarch64-clang-test`'s byte-for-byte comparisons of static programs are untouched. x86_64's static links with `-nostdlib` (every one TheTaaJ's tests make) give the same command as before.
  - `TaajLinker` is now that one function; nothing else in the port changes, and nothing outside `#if defined(__TAAJ__)`.
- **`clang-test`** (`clang64-test`, `aarch64-clang-test`): the disk gets the base package (in use, its key trusted) and `sh` in `/bin`, signed; five steps more:
  - `clang @cflags -### chello.o -o bin/q`, the same with `-pie`, and `-shared ... -o libq.so`: the three link commands, checked word for word (static: `-L/lib -Bstatic -lc`; `-pie`: `-z now`, `libc_nonshared.a`, `-L/system/lib -lc`; `-shared`: `library_note.o`);
  - `clang @cflags @dflags libc/programs/chello.c -o bin/dchello`, `dflags` being `-pie -Wl,--gc-sections -s -T user.ld` (no `-nostdlib`, no `libc.a`): clang starts ld.lld, which links against the package's files;
  - `sh -c 'bin/dchello one two; echo dchello $?'`: imaged links it with `libc.so` ahead of time (its log line checked) and it says `dchello 0`;
  - `bin/dchello` is compared, byte for byte, with what the host's ld.lld 23.1.5 makes of the host's `chello.o` with the same files in the order clang's driver gives them.

## Bugs

None found in a test: no boot was run today. Found while writing, each fixed before the commit:

1. **AArch64 would have stayed static.** The first driver change was to `TaajLinker` alone. Reading the bare-metal toolchain's code to write the AArch64 test showed that AArch64's triple (`aarch64-unknown-none-elf`) never reaches `TaajLinker`: its link job always says `-Bstatic`, and adds `crt0.o` and `-lgloss` without `-nostdlib`. `aarch64-clang-test`'s `-pie` checks would have failed. Fixed by making the link one function both use, the bare-metal job only for a dynamic link (above).
2. **An apostrophe inside `${VAR:?message}`** (`the build's ...`) in both scripts: in `clang-test.sh` `sh -n` said "Unterminated quoted string"; in `imaged-test.sh` it passed `sh -n` only because a later apostrophe closed it - the script would have read wrong from there on. Both messages reworded; the count of `'` in `imaged-test.sh` checked against the original plus the new lines.
3. **A failure hidden by `; true`.** `put-libc-package`'s first form ended a `&&` chain with `tfstool rm ... ; true`, so a failing `get` or `awk` before it would have been ignored. The optional removals are now a line of their own; the chain that writes `packages/active` fails the make.
4. **A leftover file of the same version** (an earlier run stopped half-way) would have made `tfstool put` fail ("already there"): the file of this version is removed first too.

## Tests

- `make libc-package64 libc-package-aarch64`: both built; `pkgtool show build/c/libc-0.1.0.pkg --trust build/signing.pub`: hybrid signature (Ed25519 and ML-DSA-65), the three files and `lib`.
- `put-libc-package` on scratch TaajFS images (`make --eval`): a disk with `git 2.56.1` and an older `libc 0.0.9` in use and its file - `git`'s line kept, the libc line and file replaced; run again - the same; a disk with no `packages/` - made, `libc 0.1.0`; a package that is not there - `FAIL: no ... (make libc-package64 ...)` and make stops; no temporary file left.
- `make-test-disk-from`'s expansion with `TEST_LIBC_PACKAGE=yes` and `no`: the package lines are there, before the room check, only with `yes`.
- pkgtool's rules on the real package (`pkgtool install` on a scratch image, what the package service checks too): `dynlib` built as `imaged-test` now builds it, alone - refused, "dynlib needs libc, which is not installed"; with the base package - both installed; a package carrying its own `lib/libc.so` beside it - refused, "lib/libc.so is in both libc and bad".
- `sh -n` on both scripts.
- `make llvm64`: TheTaaJ's x86_64 clang, lld and the rest rebuilt with the driver change, exit 0, no errors or warnings from `Gnu.cpp` or `BareMetal.cpp` (44 min: the whole of LLVM was compiled again, not only the three changed files, because libc's and libc++'s headers had changed since the last build). `make llvm-aarch64`: exit 0, no errors (48 min).
- **For the next test night:** `imaged64-test`, `aarch64-imaged-test`, `clang64-test`, `aarch64-clang-test`; and once, `make run64` on a copy of a run disk, to see `[packages] in use at /system: libc 0.1.0` there.

## Not done

- **(c) tcc's float-ABI note** (mail 388 item 7c): tcc on TheTaaJ links static programs only, which need no note (shlib-2's journal). It matters only if tcc is to make dynamic programs, which nobody has asked for; tcc's port is TheJat-WSL's.
- **The tests' disks** do not carry the package by default (`TEST_LIBC_PACKAGE`): a dynamic program on an ordinary test disk is refused by imaged ("libc.so is not in /system/lib"). Turning it on needs each disk's room measured.
- **Headers and `user.ld` in a package.** clang's driver finds `libc.so` in `/system/lib`, but the C headers and the linker script are still put on disks as loose files (`tools/put-llvm.sh`, `clang-test.sh`), and `-T user.ld` is still the caller's. A `libc-dev` package (`include/`, `lib/libc.a`, `user.ld`) would make `clang -pie x.c` work with no flags at all; it needs pkgtool's one-owner rule checked against the loose files first.
- **Step 7:** libc++ and Rust's std as shared libraries.

## The goals

M4: a developer on TheTaaJ builds a dynamic program or a library with clang as on any system (`-pie`, `-shared`), and it runs - imaged linking it ahead of time with the system's `libc.so`, so it starts as fast as a static one (K212). Static stays the default, so TheTaaJ building itself is unchanged. `libc.so` reaches a disk the one way every system file does: in a package signed by the build's key, which the package service checks.

## Testing note

host checks and builds only (a development-only day):

- `make libc-package64 libc-package-aarch64` - both packages built; `pkgtool show` checks the signature and lists the three files.
- `put-libc-package` on scratch images - other packages' lines kept, the old libc replaced, a missing package fails the make.
- `pkgtool install` of `dynlib` alone, with the base package, and with a second `lib/libc.so` - refused, installed, refused.
- `make llvm64` - TheTaaJ's x86_64 clang rebuilt with the driver change: exit 0, 44 min (all of LLVM, as libc's and libc++'s headers had changed).
- `make llvm-aarch64` - TheTaaJ's AArch64 clang rebuilt with the driver change (BareMetal.cpp's hook): exit 0, 48 min.
