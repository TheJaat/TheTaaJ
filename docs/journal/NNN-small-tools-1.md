# J22, J90 and K216's run disks: what was done already, proved, and the small rest (small-tools-1)

*Journal entry · TheJat-WSL, 2026-12-26. On origin/stack-night-1 caa700246 (TheKernel cc28ac6). Three items of the pending list: J22 (R5, a Makefile driving rustc), J90 (a shared libc), K216 (shared libraries: the packages on the run disk, clang++ with libc++.so). TheTaaJ only: `tools/rustc-recipe.mk` and `tools/rustc-recipe-check.sh` (new), `Makefile` (`rustc-recipe-check`; `run-disk` and `run-aarch64-disk`), `tools/rundisk-test.sh`, the rows of J22, J90 and K216, J90 out of `docs/lanes.md`. No kernel change.*

## Before starting (no rework)

- **J22.** Its row (`docs/items/thejat-vm.md`) was empty. The journals say why: kernel-build-1 (entry 1150) and user-build-1 (1151) are "J22 step 1" and "step 2". Once cargo ran on TheTaaJ (K261), J22 became cargo (mail 343). `make kernel-build-test` builds TheKernel's kernel64 on TheTaaJ, to the host cargo's ELF byte for byte. `make user-build-test` builds all 197 programs of user/, each the host cargo's bytes. Both are merged. Nothing ever drove rustc from a makefile. R5's text is in `docs/era-9-rustc.md`: every crate and program on both CPUs, the same bytes as cargo. No branch is named for J22 or R5.
- **J90.** Its row in `docs/items/era-20.md` still read "after Era 16". The work is under K216: shlib-1..11 (entries 750, 754, 759-767), imaged-1 (753), shlib-12 (1184: libc.so in the base `libc` package, on the run disk, clang `-pie` on TheTaaJ), libc-dev-1 (1185) and shlib-13 (1186). k216-shared-7 (NNN-k216-shared-7, libc++.so and libstd.so) is unnumbered but in stack-night-1. All of these branches are ancestors of this branch's base (`git merge-base --is-ancestor`).
- **K216.** The row's "Left" lists three things: the packages on the run disk; clang's driver linking C++ with libc++.so; and `killpg` in libc, after which std-shims.c goes. `killpg` is in libc (k261-macros-1, `libc/c/signal.c`), and `tools/build-std-so.sh` says std-shims.c went. The other two are open. MaK-WSL's old claim on "K216 step 7" no longer holds (every area is TheJat-WSL's now; MaK-WSL tests).

## J22: done as cargo, and R5's shape shown on the host

J22 is done: cargo on TheTaaJ builds TheTaaJ's kernel and programs to the host's bytes (1150, 1151). That decision, mail 343, made a whole-tree makefile pointless. The pending list asked for proof of the row's own words, "a Makefile driving rustc without cargo, checked against cargo on the host". It now has one, kept small:

- **`tools/rustc-recipe.mk`** drives rustc crate by crate, in dependency order, with no cargo. Each crate is a few variables: its root file, the directory rustc runs in, lib or bin, the edition, and its dependencies (each becomes `--extern NAME=OUT/libNAME.rlib`). The flags are cargo's release flags, as `cargo build --release -v` prints them. Today it builds two crates: `fat`, TheTaaJ's FAT crate, and `tools/esptool`, a program that uses it.
- **`tools/rustc-recipe-check.sh`** (`make rustc-recipe-check`, a few seconds) builds the same crates twice, with the makefile and with cargo, using the same rustc, and compares each program.

Cargo adds two things a makefile cannot: `-C metadata` and `-C extra-filename`, hashes cargo computes itself. rustc puts the metadata hash into every symbol's name. Two places in the program depend on those names: the symbol table, and the build id that ld computes over the whole file. Measured: the two programs differed in exactly 20 bytes after `strip`, the build id note. So the check compares two things:
- every section but `.symtab`, `.strtab` and `.shstrtab`: the same names, sizes, addresses and offsets;
- the programs after `objcopy --strip-all --remove-section=.note.gnu.build-id`, which must be the same byte for byte.

A path dependency's root is given to rustc as an absolute path, as cargo gives a crate outside its workspace. That path goes into the program's panic messages: with a relative path, `.rodata` was 136 bytes shorter.

## J90: done; proved by its boots

Every part of "a shared libc, dynamic linking for programs that want it" is merged, and nothing is missing from the goal:

- `libc.so`: libc's position-independent build (`make libc-shared64`, `tools/build-libc-so.sh`).
- The signed base `libc` package (`libc.so`, `libc_nonshared.a`, `library_note.o`) at /system/lib, on the run disk by default.
- imaged links a program that asks for it with `libc.so` ahead of time: every relocation, thread-locals, constructors, RELRO, `dl_iterate_phdr`, `dlopen`. It also handles restart and upgrade (shlib-13).
- clang on TheTaaJ links `-pie` against the package (`clang64-test`).
- Static stays the default.

Booted on this branch: `imaged64-test` and `dynpaged64-test` passed (Testing note). The row says done, with the entries. J90 also leaves `docs/lanes.md`'s table, as lanes-check asks for a done item.

## K216: the packages on the run disks

- **`run-disk`** (the PC's) now also depends on `cxx-package64`. Under `RUN_LIBC_PACKAGE` (default yes), beside libc and libc-dev, it puts the `libunwind` and `libc++` packages into the disk's store and marks them in use, through `put-store-package` (shlib-12's macro, which keeps the user's other lines in `packages/active`). That is about 1.3 MB more.
- **`run-aarch64-disk`** gets the same four packages: libc and libc-dev were not on AArch64's run disk before either (libc-dev-1's "Left").
- **`tools/rundisk-test.sh`** (`rundisk64-test`) checks more:
  - on the host: the four packages in use in `packages/active`, and each package's file in `packages/`;
  - in the boot: `ls /system/lib` lists `libc.so`, `libunwind.so` and `libc++.so`, which only happens when the package service has the packages in use.

## Bugs

1. **A relative output directory went into each crate's directory** (my own, before the push).
   - Evidence: after the J22 mutants, run with `tools/rustc-recipe-check.sh build/rustc-recipe-mut`, a `fat/build/rustc-recipe-mut` was left in the tree.
   - Cause: the recipe runs rustc inside each crate's directory (`cd NAME_DIR`), so a relative `--out-dir` is taken from there.
   - Fix: the recipe makes OUT absolute (`override OUT := $(abspath $(OUT))`), and so does the check.
   - Proof: `tools/rustc-recipe-check.sh build/rr-rel` passed and left nothing under fat/; `make -f tools/rustc-recipe.mk OUT=build/rr2` wrote build/rr2/esptool and libfat.rlib.

The other changes are two disk recipes and a test's checks; each test passed the first time it ran.

- **The independent review** found no real bugs. From it: `tools/rustc-recipe-check.sh` deleted whatever OUT it was given (`... check.sh .` would have deleted the tree it ran in). It now refuses an existing OUT unless the check made it (a `.rustc-recipe` marker inside); checked by hand: `. ` refused, the tree intact, a fresh path passes, and `make rustc-recipe-check` still passes.

## Not done

- **clang's driver linking C++ with libc++.so.** `tools::taaj::constructLinkJob` (`ports/llvm/clang/lib/Driver/ToolChains/Gnu.cpp`) adds no C++ library for any link. What is needed:
  - when `-pie` or `-shared` and the driver is in C++ mode (`TC.ShouldLinkCXXStdlib(Args)`), add `-lc++ -lunwind` before `-lc`, found in /system/lib;
  - a `libc++-dev` package holding libc++'s headers, so that clang++ on TheTaaJ can compile against them.
  
  Testing either needs LLVM for TheTaaJ built again (`make llvm64`). No worktree's LLVM build is close enough to this tree to rebuild only the driver: libc's headers changed under all of it. This lane was told not to rebuild LLVM.
- **rust-std on the run disk.** `rust-std-package64` builds std's shared library with the rust-taaj toolchain's std (`tools/build-std-so.sh`), which this lane did not build. Adding it is one `put-store-package` line once that build is part of `run-disk`'s dependencies.
- **A boot of AArch64's run disk.** `run-aarch64-disk` was built, and its store was checked on the host (below). No test boots it: `make run-aarch64` is interactive.
- **R5's whole recipe** (every crate, both CPUs, by a makefile): superseded by cargo (mail 343), not made.

## Testing note

- **J22, host:** `make rustc-recipe-check` passed: "esptool, built by make driving rustc (crates: fat esptool), is cargo's program byte for byte but its symbols' hashes (427152 bytes stripped)". Ten hand mutants, each applied alone and then restored, were all caught by the check:
  - in the recipe: opt-level 2; fat's root relative; no `-C strip=debuginfo`; no `--extern fat` (the build fails); embed-bitcode=yes with one codegen unit; esptool built as a lib; `-C target-cpu=native`;
  - in the check: the build id kept; the symbol tables' sections compared too; the unstripped program compared.
- **J90, boots** (this branch, TheKernel cc28ac6): `imaged64-test` passed (not dynamic, sealed, refused; programs linked ahead of time with /system/lib's libc.so, "libc.so's giving libc.a's answers"); `dynpaged64-test` passed ("a linked program paged in from its big library; the library upgraded under a running one").
- **K216:**
  - `cxx64-test` passed: imaged linked dcxxlib, dcxxhello, dcxxfs and dcxxnew with libc++.so, libunwind.so and libc.so; "dcxxlib's 73 checks passed".
  - `rundisk64-test` (`VPLAY=no`) passed: "libc, libunwind and libc++ shared at /system/lib". The boot's `ls /system/lib` listed `1277600 libc++.so`, `2221648 libc.so`, `48656 libunwind.so`, beside libc.a, libc_nonshared.a and library_note.o.
  - Hand mutants of the run disk, each alone, then restored; each made a fresh run disk, then ran the test's own package check on it:
    - the libc++ line taken out of `run-disk`: caught ("the libc++ package is not in use");
    - the libunwind line taken out: caught;
    - `RUN_LIBC_PACKAGE=no`: caught ("the libc package is not in use");
    - the unchanged recipe passed;
    - the boot check, run on the kept boot log with `libnothing.so` in place of a library: caught.
  - `make run-aarch64-disk VPLAY=no`: `packages/active` holds terminfo, libc, libc-dev, libunwind, libc++ and notes, each package file is in `packages/`, and 9361 blocks are free.
- **quickboot64-test** passed: "the boot for use reached the shell in 1.750 s".
- **Reviewed:** I re-read each commit's whole diff before committing.
  - Found: the check script's `cargo` ran inside a `while read` loop fed from a file, so it was given `< /dev/null`.
  - Found: K216's row first said "one names `-lc++ -lunwind` oneself", which no test showed; it now says the driver adds no C++ library.
  - Checked: the recipe's `-L` path, which is relative to the crate's directory, as the tree's `.cargo/config.toml` gives it; that `put-store-package` replaces only its own package's line; and that the new run-disk lines sit inside `HAVE_CC`, as `cxx-package64` itself does.
