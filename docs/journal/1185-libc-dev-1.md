# libc-dev-1 (K216): the libc-dev package, and clang on TheTaaJ with no flags

*Journal entry #1185 · MaK-WSL, 2026-12-22. On `shlib-12` (06a681ec9; TheKernel 82fb93d), unmerged. K216's step 6, the part shlib-12's Not done named ("a `libc-dev` package ... would make `clang -pie x.c` work with no flags at all"); for M4, "a developer can SSH in and work on it". Built on a development-only day (the user, 2026-12-22): host checks and builds only; the boot tests are grown for the next test night, not run. Files: `Makefile`; `ports/llvm/clang/lib/Driver/ToolChains/Gnu.cpp`, `Gnu.h`, `Clang.cpp`, `BareMetal.cpp` (TheTaaJ's LLVM port: inside `#if defined(__TAAJ__)`); `user/src/bin/shell.rs` (the `with` grants) and `EXPECT_GIVE` in the Makefile; TheKernel's `kernel64/scripts/clang-test.sh`; `docs/shared-libraries.md`, `docs/using-taaj.md`.*

## Why

After shlib-12 a developer on TheTaaJ could build a program with clang only by giving it what TheTaaJ's own build gives on the host: `--target=x86_64-unknown-none-elf -ffreestanding -fPIE -fstack-protector-strong -Xclang -fstack-clash-protection -nostdlibinc -isystem /include`, then `-static -nostdlib -T user.ld -Wl,-pie,--no-dynamic-linker,-z,text ... lib/libc.a` - with the headers, `libc.a` and `user.ld` put on the disk as loose files (`tools/put-llvm.sh`). `clang x.c -o x` with no flags compiled with no headers found, and linked a program at a fixed address against `/lib`'s `libc.a`, with no linker script: not a program TheTaaJ's loader takes as make's are taken. On any other system `cc x.c` just works.

Searched first (`git log --all -i --grep 'libc-dev\|isPIEDefault\|AddClangSystemIncludeArgs'`, `git log --all -S 'libc-dev'`, `docs/items`, the mailbox): only shlib-12's Not done and K216's row name it.

## What changed

- **The `libc-dev` package** (`make libc-dev-package64`, `make libc-dev-package-aarch64`; `build/c/libc-dev-0.1.0.pkg`, `build/c-aarch64/...`, about 3.7 MB, signed by the build's key, `--needs libc`): `include/**` (every file of `libc/include`, 84 of them in 8 directories), `lib/libc.a` (make's own, `C_BIN`'s or `C_A64_BIN`'s) and `lib/user.ld`. The package store shows them at `/system/include` and `/system/lib`. No file is in both it and `libc` (libc.so, libc_nonshared.a, library_note.o): pkgtool's one-owner rule holds.
- **Which disks:** the run disk, with `libc` (`RUN_LIBC_PACKAGE=yes`, the default, now puts both: a developer works on the machine one uses); the tests' disks with `TEST_LIBC_DEV_PACKAGE=yes`, a switch of its own - 4 MB more on a disk, which only a test that compiles on TheTaaJ needs, and the test disks' room is measured (`TEST_DISK_MIN_FREE`) - which puts `libc` too, since libc-dev needs it. `put-libc-package` is now `put-store-package DISK PKG NAME` (the same steps, the package's name a parameter), and `put-libc-dev-package` beside it.
- **clang's defaults on TheTaaJ's own triple** (`{x86_64,aarch64}-unknown-taaj`, clang's default there, `tools/build-llvm.py`). `tools::taaj::hasDefaults` (Gnu.cpp) says which triples: x86_64 or AArch64, no OS, and not one the bare-metal toolchain takes - so `*-none-elf`, which TheTaaJ's build and tests name, keeps every job it had, and what clang writes for it is still the host's clang's byte for byte. For those triples (Generic_ELF's):
  - **headers:** `-internal-isystem <sysroot>/system/include`, then `<sysroot>/include` (disks made before libc-dev, with loose headers) - the place make's `-isystem libc/include` has, before clang's own headers. Not with `-nostdinc` or `-nostdlibinc`. (`Generic_GCC::AddClangSystemIncludeArgs`.)
  - **position-independent code:** `-fPIE` by default (`Generic_GCC::isPIEDefault`); `-fno-pie` still wins.
  - **the stack protector:** `-fstack-protector-strong` (`Generic_GCC::GetDefaultStackProtectorLevel`); and **stack-clash protection** (Clang.cpp's `RenderSCPOptions`, which upstream renders only for Linux, FreeBSD and Fuchsia - here on by default). `-fno-stack-protector` and `-fno-stack-clash-protection` still win.
  - **the links** (`tools::taaj::constructLinkJob`, TaajLinker's comment states them all):

    | given | ld.lld gets | the C library |
    |---|---|---|
    | nothing, `-static-pie`, or `-static -pie` | `-pie --no-dynamic-linker -z text -Bstatic` - a static PIE, randomised by the kernel's loader as make's programs are (aslr-c-1) | `libc.a`: `-L/system/lib -L/lib -lc` |
    | `-static` or `-no-pie` | `-Bstatic` - at user.ld's fixed address | the same |
    | `-pie` | `-pie -z now` (shlib-12) | `libc_nonshared.a`, `-L/system/lib -lc` (libc.so; imaged links it) |
    | `-shared` | `-shared -z now` (shlib-12) | `library_note.o`, `-L/system/lib -lc` |
    | `-r` | `-r` | none |

    and for a program (not `-shared`, not `-r`) `-T /system/lib/user.ld` unless the caller gave a script (`-T`, `-Wl,-T`, `--script`; not `-Ttext` and the like); on AArch64 `-z max-page-size=4096 --defsym=TAAJ_SEGMENT_SPACING=0x10000` unless given (make's `TAAJ_A64_LDFLAGS`). A library gets no script and no page flags, as `tools/build-libc-so.sh` links libc.so (lld's AArch64 default, 64 KiB pages, is its `-z max-page-size=65536`). Every path is under `--sysroot` if one is given. `-Bstatic` comes before the inputs, as make's `-static` does: a `libNAME.so` in `/system/lib` is never taken for `-lNAME`.
  - `*-none-elf`'s dynamic links (handed over by the bare-metal toolchain) and other triples with no OS stay shlib-12's exactly.
- **`with files`, `with readonly` and `with programs` give /system too** (`user/src/bin/shell.rs`): the packages service ("packages"), which nobody can change. Without it a compiler started so - the only way clang and ld.lld are started, as they are not in `/bin` with a manifest - saw no `/system`, and neither shlib-12's `-pie` link nor anything here could find its files (Bugs, 2).
- **`clang-test`** (`clang64-test`, `aarch64-clang-test`): the disk gets the libc-dev package too (`LIBC_DEV_PKG`), in use beside libc; eight steps more:
  - `clang -### libc/programs/chello.c -o bin/q`, no flags: the compile job checked for `-triple ARCH-unknown-taaj`, `-pic-level 2 -pic-is-pie`, `-stack-protector 2`, `-fstack-clash-protection`, `-internal-isystem /system/include -internal-isystem /include` (each looked for on its own: the line is long); the link for `-pie --no-dynamic-linker -z text -Bstatic`, the page flags on AArch64, `-T /system/lib/user.ld -L/system/lib -L/lib -lc`;
  - the same with `-fno-pie -fno-stack-protector -fno-stack-clash-protection -nostdlibinc -c ... -o nopie.o`: its compile job has none of them;
  - `-### -static`, `-### -pie`, `-### -shared` on the default triple: their links, word for word;
  - `clang libc/programs/chello.c -o bin/plain`, no flags; `sh -c 'bin/plain one two; echo plain $?'` says `plain 0`, and chello's lines appear a fourth time; on the host, `bin/plain` read with llvm-readelf is DYN with no INTERP, NEEDED or TEXTREL - a static PIE;
  - `clang -H -c libc/programs/cwords.c`: a header read from `/system/include`;
  - the counts: clang exits 0 eighteen times (eleven before), the ld.lld clang starts three times (two).
  - shlib-12's `-###` check of `@cflags chello.o -o bin/q` (x86_64) corrected (Bugs, 1).

## Bugs

None found in a test: no boot was run today. Found while building, each fixed before the commit:

1. **shlib-12's x86_64 `-###` check expected the wrong link.**
   - *Evidence:* a host clang built from shlib-12's driver files with `-D__TAAJ__` (below, Tests) gives, for `clang --target=x86_64-unknown-none-elf ... -### chello.o -o bin/q`, `"ld.lld" "-Bstatic" "-m" "elf_x86_64" "crt0.o" ... "chello.o" "--start-group" ... "-lc" "--end-group" "-o" "bin/q"`; clang-test expected `"ld.lld" "chello.o" "-L/lib" "-Bstatic" "-lc" "-o" "bin/q"` and would have failed at the next test night.
   - *Cause:* LLVM 23's driver gives `{i386,x86_64}-*-none-elf` to the bare-metal toolchain (`isX86BareMetal`, BareMetal.cpp), as it gives AArch64's; under LLVM 18 x86_64's went to Generic_ELF, TaajLinker's. shlib-12's comments (TaajLinker's, Gnu.h's) said the same old thing.
   - *Fix:* one check for both CPUs, the bare-metal static link; the comments say which toolchain each triple gets.
   - *Proof:* the check's pattern matched against the host driver's output for both CPUs (Tests).
2. **A compiler started with `with` saw no /system.**
   - *Evidence:* `Grant::Files`, `Grant::ReadOnly` and `Grant::Programs` (shell.rs) named files, tmp, dev, proc (and init, imaged) - not "packages", which `taaj::with_mounts` mounts at `/system`. clang-test starts clang `with programs`; its ld.lld, started by clang, has clang's names. So shlib-12's `clang -pie` would have found no `/system/lib/libc_nonshared.a`, and here no header and no `libc.a`.
   - *Cause:* /system was new (J99) when the grants were written, and nothing a `with` program ran needed it until a compiler on TheTaaJ looked there.
   - *Fix:* "packages" in all three grants. It can change nothing (the packages service refuses every change, whoever asks), so `with readonly` gets it too. The shell's namespace has it (`shell.service`: `uses packages`), as it has `imaged`, which `with programs` already gave; in a user's session a name the session lacks is left out, as before.
   - *Proof:* `make user64` builds; the boot test's dynamic and no-flag links need it, so tonight's `clang64-test` proves it.
3. **A linker script given as `-Wl,-T,...` would have had a second added.** The first form of the default `-T` looked only at clang's own `-T`. Fixed: `-Wl,`/`-Xlinker` values starting `-T` (but not `-Tbss`, `-Tdata`, `-Ttext`), `--script` or `-script` count as a script given. Proof: the host driver's jobs for `-Wl,-T,my.ld` (no default script) and `-Wl,-Ttext=0x1000` (the default kept).
4. **`-static -pie` would have been a fixed-address link.** The first form took any `-static` as "fixed". GCC takes `-static -pie` as a static PIE; so does this now (`-pie` after `-static`, with no `-no-pie`). Proof: the host driver's job for it.
5. **The boot test's `EXPECT_GIVE` would have failed with the grants' change.** It matched the registry's audit lines for `with files given` and `with readonly given` to the end of the line (`files tmp dev proc\s*$`), and `given`'s own list of its names. Fixed: `packages` at the end of each, as the registry prints the names in the order the shell gives them (`user/src/bin/registry.rs`). Searched for the other lines the grants show in: `[registry] shell gave NAME:` (only tpm-test's, a manifest's program), `given`'s count of the root's entries (a pattern, `[0-9]+`), a `with` program listing `/` (none in the tests).

## Tests

- **A host driver with TheTaaJ's changes:** clang's driver runs on TheTaaJ only when built for it, so its jobs were checked on the host instead: `Gnu.cpp`, `Clang.cpp` and `BareMetal.cpp` compiled with `-D__TAAJ__` against the host LLVM 23.1.5 build's headers, put into a copy of its `libclangDriver.a`, and clang linked again - once with shlib-12's files (`git show HEAD:...`), once with these (in `build/libc-dev-host/`, not committed). Both ran `-###` for 36 command lines:
  - unchanged, word for word: every line `clang-test.sh` runs with `@cflags` (`*-none-elf`: the compiles, the static link, `-pie`, `-shared`, `@lflags`' chello2, `@dflags`' dchello, `-nostdlib`) on both CPUs; `x86_64-linux-gnu` and `aarch64-linux-gnu`; and on the default triple `-fno-pie -fno-stack-protector -fno-stack-clash-protection -nostdlibinc`, `-shared` on both CPUs;
  - changed, as the table says: no flags (both CPUs), `-static`, `-no-pie`, `-static-pie`, `-static -pie`, `-pie` (both CPUs: the script and AArch64's page flags added), `-r` (no `-lc`), `-T my.ld`, `-Wl,-T,my.ld`, `-Wl,-Ttext=0x1000`, `-Wl,-z,max-page-size=65536` (the defsym kept, the page size not added), `-rdynamic`, `-nostdlib` (a static PIE with the script, still no libraries), `-nostdinc` (no header directories), `-fstack-protector` (level 2 kept: `max(SSPOn, default)`, as clang does), `--sysroot=/sr` (every path under it).
- **The same host driver, compiling and linking:** with a sysroot holding `libc/include` at `system/include` and make's `libc.a` and `user.ld` at `system/lib`, `clang --target={x86_64,aarch64}-unknown-taaj --sysroot=... -fuse-ld=lld X.c -o X` for chello, cwords, cstdio, cprimes, cfloat: all ten built with no warnings; each DYN (`FLAGS_1 PIE`), no INTERP, NEEDED or TEXTREL, at user.ld's addresses (AArch64's segments 64 KiB apart); `__stack_chk_*` linked in; `-H` reads `system/include/stdlib.h`.
- **clang-test's new checks, on the host:** the `-###` output of that driver, written as the log would have it, passed the new checks for both CPUs (and the corrected bare-metal one); with `"-pic-is-pie"` taken out, the -fPIE check failed, as it should. The llvm-readelf check: make's `build/c/chello` and the host-made static PIEs pass; `build/c/dynamic/chello` (dynamic) fails it.
- **The packages:** `make libc-dev-package64 libc-dev-package-aarch64` (19 s; libc.a was built); `pkgtool show ... --trust build/signing.pub`: hybrid signature (Ed25519 and ML-DSA-65), `needs libc`, 84 headers in 8 directories, `lib/libc.a`, `lib/user.ld`; no file in both libc and libc-dev (both CPUs). `pkgtool install` on scratch TaajFS images: libc-dev alone - refused, "libc-dev needs libc, which is not installed"; with libc - both installed, `include/sys/types.h`, `lib/libc.a` (each CPU's) and `lib/user.ld` the tree's byte for byte; a third package with `lib/user.ld` - refused, "lib/user.ld is in both libc-dev and bad".
- **`put-libc-dev-package`** on a scratch image (`make --eval`): a disk with `git 2.56.1`, `libc-dev 0.0.9` (and its file) and `libc 0.1.0` - git's and libc's lines kept, libc-dev's replaced and the old file gone; run again - the same; `put-libc-package` after it - libc-dev's line kept; a package that is not there - `FAIL: no ... (make libc-dev-package64 or libc-dev-package-aarch64)`, make stops.
- `make-test-disk`'s expansion (`make -n --eval`): no package lines by default; libc's with `TEST_LIBC_PACKAGE=yes`; libc's and libc-dev's with `TEST_LIBC_DEV_PACKAGE=yes`.
- `make llvm64`: 33 files of LLVM compiled again (the driver's) and clang linked, exit 0, no errors or warnings, 1 min 37 s. `make llvm-aarch64`: the same, 1 min 33 s.
- `make user64` (the shell): exit 0, 10 min (libc's crates and every program built again).
- `sh -n kernel64/scripts/clang-test.sh`; `make -n clang64-test aarch64-clang-test` (the script gets `LIBC_DEV_PKG`).
- `python3 tools/lanes-check.py`, `python3 tools/journal-check.py`.
- **For the next test night:** `clang64-test`, `aarch64-clang-test` (these prove bugs 1 and 2's fixes and every default on TheTaaJ); `imaged64-test`, `aarch64-imaged-test` (unchanged, shlib-12's); `boot64-test` (`EXPECT_GIVE`, bug 5) and the tests that start programs `with` (tools, cmake, cargo, cxx: a `/system` they now see).

## Not done

- **`--gc-sections` and `-s`** are not defaults: make links with both, and chello made with no flags is 1.4 MB, not 163 KB, since all of libc.a's sections reachable from its members stay. No system's compiler does either by default; `-Wl,--gc-sections -s` gives make's size.
- **`-ffreestanding` and `-mno-red-zone`** are not defaults, rightly: a program on TheTaaJ is hosted (its libc has the whole C library), and the kernel's signal delivery skips the red zone (`kernel/kernel64/src/signals.rs`).
- **AArch64's run disk** (`run-aarch64-disk`, so `llvm-put-aarch64`'s disk) gets neither package: shlib-12 put libc only on the PC's run disk. Its loose `/include` and `/lib/libc.a` (put-llvm.sh) still work, through the `/include` and `-L/lib` the driver looks in after `/system`.
- **The loose headers and libc.a** that `tools/put-llvm.sh` and `put-tcc.sh` put on disks stay: tcc reads them, and older disks have them. Once every disk with a compiler has libc-dev, put-llvm.sh's can go.
- **`*-none-elf`** keeps the bare-metal toolchain's defaults on purpose (the byte-for-byte tests); a developer naming it gets what the host's clang gives.
- **Step 7:** libc++ and Rust's std as shared libraries.

## The goals

M4: on TheTaaJ, `clang x.c -o x` with no flags makes a program as TheTaaJ's own build makes them: position-independent and put at a random place by the kernel's loader, with the stack protector and stack-clash protection, linked with the C library from a signed package in the store - no loose files, no response files of options. `-pie` and `-shared` keep shlib-12's dynamic meaning and take the same package's headers and script. The host's clang is unchanged (everything is inside `__TAAJ__`), so the tests that compare TheTaaJ's clang with it byte for byte still hold.

## Testing note

host checks and builds only (a development-only day):

- A host clang with the driver changes (`-D__TAAJ__`, the host LLVM 23.1.5 build's libraries) against one with shlib-12's: 36 `-###` lines; every `*-none-elf` line clang-test runs, and the Linux triples, unchanged; the default triple's jobs as the table says.
- The same driver compiles and links five C programs with no flags for each CPU against a sysroot laid out as the packages lay it: static PIEs, no interpreter, libraries or text relocations.
- clang-test's new checks against that driver's output (both CPUs): matched; a broken one fails.
- `make libc-dev-package64 libc-dev-package-aarch64`: built; `pkgtool show` checks the signature; no file in both libc and libc-dev; `pkgtool install` refuses it without libc and a second owner of `lib/user.ld`.
- `put-libc-dev-package` on scratch images: other lines kept, the old version replaced, a missing package fails the make.
- `make llvm64` and `make llvm-aarch64`: the driver's 33 files and clang, exit 0, 1 min 37 s and 1 min 33 s.
- `make user64` (the shell's grants): exit 0, 10 min.
- `sh -n` on clang-test.sh; `make -n clang64-test aarch64-clang-test`.
