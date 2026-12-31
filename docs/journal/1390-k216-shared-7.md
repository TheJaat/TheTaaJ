# k216-shared-7 (K216 step 7): libc++ and Rust's std as shared libraries

*Journal entry · MaK-WSL, 2026-12-25. On `main` (831046758; TheKernel e5ffca9). K216 step 7 (`docs/items/era-20.md`), claimed by MaK-WSL in mail 547. Files: `tools/build-cxx.sh` (its "shared" mode), `tools/build-std-so.sh` (new), `ports/rust/dynamic/` (new: the dynamic targets, `std-shims.c`), `libc/programs/cxxnew.cpp` (new), `user/src/bin/imaged/link.rs` (PT_DYNAMIC's size), the `Makefile`, `docs/shared-libraries.md` §5d; TheKernel's `kernel64/scripts/cxx-test.sh` and `std-test.sh`. Nothing of libc's own (TheJat-WSL's): `std-shims.c` stands in for the one function std needs that libc.so lacks.*

## Why

K216's last step: "libc++ and Rust's std shared". Since shlib-12 a C program can be linked with `libc.so` and imaged links it ahead of time, so the C library's code is in memory once for every program. A C++ program still carried its own copy of libc++, libc++abi and libunwind (about 0.8 MB in the smallest), and a Rust std program its own std (1.3 MB): every C++ or Rust program on a disk, and every one running, paid for them again.

## What was there (searched first)

`git log --all -i --grep 'K216\|shlib'`, `grep '| K216 |' docs/items`, every shlib journal (750-767, 1184, 1186), `docs/shared-libraries.md`, and the branches for "libc++.so", "prefer-dynamic", "dylib": nothing of step 7 but shlib-13 (restart and upgrade, which it calls step 7 too). What this builds on:

- **imaged** links a program with its `DT_NEEDED` libraries ahead of time, from `/system/lib` only, by name (`link.rs`): RELATIVE, GLOB_DAT, JUMP_SLOT, `64` and the TLS relocations; TLS of several objects in one block; every object's constructors; RELRO; a table of objects for `dl_iterate_phdr` (shlib-6, made for exactly this: "so an unwinder finds a library's code and its PT_GNU_EH_FRAME"). It refuses copy relocations, IFUNCs and a missing symbol.
- **Libraries come in packages** (shlib-12): signed by the build's key, a file has one owner, `--needs`. J99's `/system` rules (j99-system-1, -2): `/system` is what the packages in use hold, read-only; a package's *programs* get only their manifest's names. A library is code, not rights (design §6): these packages have no programs and no manifest.
- **libc++** is built by `tools/build-cxx.sh` into `libc++.a`, libunwind bare-metal (it finds `.eh_frame` between `cxx.ld`'s symbols). **Rust's std** is built per program by `-Zbuild-std` from the toolchain `tools/build-std.sh` patches (`host-tools/rust-taaj`, shared by every tree on this machine).

## Design

**Three packages, three libraries**, each at `/system/lib`, signed by the build's key, as libc's:

| package | file | needs |
|---|---|---|
| `libunwind` | `libunwind.so` | libc |
| `libc++` | `libc++.so` (libc++abi in it) | libc, libunwind |
| `rust-std` | `libstd-HASH.so` | libc, libunwind |

- **libunwind is its own library**, as LLVM's build makes it: one unwinder in a process, for C++'s exceptions and Rust's panics alike. Built *not* `_LIBUNWIND_IS_BAREMETAL`: then it takes the ordinary ELF way, `dl_iterate_phdr` (libc.so's, from imaged's objects table) and `dladdr`, and finds the tables of whichever object holds an address - a throw from libc++.so's code through the program's frames to its catch.
- **libc++.so is not `-Bsymbolic`.** A program may replace `operator new`; the library's own allocations must then reach the program's, and its copies of inline functions and typeinfo must be the program's. imaged resolves the program first, as any ELF dynamic linker. `build-cxx.sh` checks it: libc++.so must keep a relocation against `_Znwm`, or the build fails. `cxxnew` checks it on TheTaaJ.
- **Built from the same sources as `libc++.a`**, a second time with `-fPIC -fno-plt` (`build-cxx.sh ARCH OUT FLAGS shared C_DIR`, objects in `OUT/obj-pic`; `libc++.a` and `obj/` untouched - rebuilt with the script as it was on `main`, `libc++.a` is byte for byte the same). Linked `-z now -z defs --eh-frame-hdr`, with the float-ABI note (`library_note.o`) and the compiler's helpers (`libc_nonshared.a` without its `dynamic_start.o`).
- **A C++ program linked with them** (`make cxx-shared64`, `CXX_DIR/dynamic/`): compiled `-fPIE -fno-plt`, linked `-pie -z now --eh-frame-hdr` with `libc_nonshared.a`, `libc++.so`, `libunwind.so`, `libc.so` and **no linker script**: `user.ld` throws `.eh_frame` away and `cxx.ld` has no `.dynamic`; lld's own layout keeps both (imaged-test's `dynhello` is linked the same way).
- **Rust's std as a library: yes, for programs built against that very build.** Rust has no stable ABI. A program built `-C prefer-dynamic` against one std build and run with another would call functions whose layouts differ, with nothing to say so. So:
  - the library's SONAME, and with it every such program's `DT_NEEDED`, is `libstd-HASH.so`, HASH (16 hex digits of SHA-256) covering the patched toolchain's stamp (std's and libc's patches, the targets, libc's headers), `rustc -vV`, the dynamic target, `build-std-so.sh` and `std-shims.c`. imaged finds a library in `/system/lib` by that name and no other way, so a program built against another std is **refused** ("its library libstd-....so is not in /system/lib"), never linked with the wrong one. Two builds can be installed side by side; an upgrade of the toolchain gives a new name, and the old programs keep the old library until they are rebuilt.
  - `-C metadata=taaj-HASH` as well: every Rust symbol's mangled name carries a hash of its crate's metadata, so even a library renamed by hand leaves a mismatched program's symbols unresolved, and imaged refuses a missing symbol.
  - That is the loader's hash check the item asked for, with no new code in imaged: its lookup by name and its refusal of a missing symbol are the check.
- **How std is built** (`tools/build-std-so.sh`): not with `-Zbuild-std`, which makes std an rlib whatever its `Cargo.toml` says (`crate-type = ["dylib", "rlib"]`) - the first try linked rusthello with a static std and only libc.so and libunwind.so dynamic. Instead cargo builds `-p std` (features `panic-unwind,backtrace`, as `-Zbuild-std` gives a program) in the library's own workspace, from a copy in the build directory: hard links, and a `Cargo.lock` of its own, because cargo writes the lock file (the libc crate is the patched one) and `host-tools/rust-taaj` is shared by every tree. The script then makes a sysroot: the library and its metadata under HASH's name, and the rlibs of what it is made of - but not `libstd.rlib`, so a program can only be linked with the library. A program is then built with `--sysroot` and `-C prefer-dynamic`, and no `-Zbuild-std`.
- **Rust's dynamic target** (`ports/rust/dynamic/ARCH-unknown-taaj.json`): the static target's, with `dynamic-linking`, PIE, `relocation-model` pic, full RELRO, no `-static`, and `post-link-objects`: `libc_nonshared.a` for a program, `library_note.o` for a library. Same file name, same `target_os`; in a directory of its own, so the static target, std's build stamp and every static program are unchanged. Static std stays the default.
- **`tools/build-std.sh` is not changed**: the toolchain stamp covers the script itself, and a new stamp would rebuild `host-tools/rust-taaj` - shared by every tree on the machine - under the other sessions' builds.
- **The packages** (`make cxx-package64`, `rust-std-package64`, and `-aarch64`), on the test disks that use them; the run disk is left as it is (only libc's packages go there, `RUN_LIBC_PACKAGE`).

## Measurements

All with `make` on MaK-WSL (KVM for x86_64 boots, AArch64 emulated). File sizes in bytes; "static" is the program as `make cxx64`/`rusthello64` build it, "shared" as linked with the libraries.

**Program files:**

| program | x86_64 static | x86_64 shared | AArch64 static | AArch64 shared |
|---|---|---|---|---|
| cxxhello | 861 808 | 33 560 | 866 744 | 32 072 |
| cxxnew | 817 080 | 12 816 | 827 536 | 13 872 |
| cxxfs | 1 037 000 | 151 152 | 1 035 160 | 147 408 |
| cxxlib | 1 302 880 | 205 256 | 1 291 816 | 204 592 |
| rusthello | 1 328 272 | 119 816 | 1 397 520 | 113 680 |

**The libraries** (each once on a disk, and in memory once for every process): libc++.so 1 277 600 / 1 316 728 (x86_64 / AArch64), libunwind.so 48 656 / 50 680, libstd-HASH.so 1 315 256 / 1 269 576, beside libc.so's 2 174 304 / 2 071 040.

**Memory per process** (cxx64-test and std64-test on x86_64, imaged's line for each image and `top -n 1` with two of each `cxxnew hold` running):

| image | pages in all | the libraries' own (shared) | its own |
|---|---|---|---|
| dcxxnew | 908 | 846 | 58 |
| dcxxhello | 913 | 846 | 63 |
| dcxxfs | 944 | 846 | 94 |
| dcxxlib | 958 | 846 | 108 |
| drusthello | 930 | 855 | 71 |

- The 846 pages (3.3 MiB: libc.so, libc++.so, libunwind.so) are the same frames in every C++ process (spawn-5's composed images): mapped once for all of them. A static C++ program's code is shared only between copies of that same program: two different C++ programs carry two copies of libc++ (0.8-1.3 MB each, the file sizes above).
- What `top` charges each process (its own pages: writable data, stack, heap): **cxxnew 408-412 KiB, dcxxnew 548 KiB**. A shared program pays about 136 KiB *more* of its own: the libraries' writable data (libc.so's data and bss above all) is whole in every process, where a static link keeps only the part the program uses. So shared libraries save memory from the second different C++ (or Rust) program on, not for one alone - a cost worth knowing before making the system's own programs dynamic.

**Start time** (x86_64, KVM, libc's `TAAJ_SPAWN_TIMES`, three starts each by sh, the image kept after the first):

| | header and imaged | init's answer (the kernel's spawn_image) | the start in all |
|---|---|---|---|
| cxxnew (static) | 16-31 us | 129-236 us (47-82 us) | ~0.2-0.3 ms |
| dcxxnew (shared, kept image) | 282-451 us | 374-468 us (250-367 us) | ~0.7-0.9 ms |
| rusthello (static) | 19-22 us | 95-168 us (31-37 us) | ~0.2 ms |
| drusthello (shared, kept image) | 630-639 us | 290-332 us (223-263 us) | ~0.9-1.0 ms |

- The shared start is slower by about 0.5-0.7 ms: asking imaged (its answer took 170-560 us from the kept image) and the kernel's mapping of a 900-page image with its ~5 800 RELATIVE relocations (spawn_image 250 us against 50 us). The first start of each links it: 9-15 ms on TheTaaJ for a C++ program (68 ms the very first, reading libc++.so in), 35 ms for drusthello. The shell's `time` says 0.00-0.01 s for each: too coarse to tell them apart.
- Not a gain yet: K216's aim was a dynamic start as fast as a static one. The relocation count is the lever (a kept image could be kept relocated for its base, or the libraries' RELRO pages shared ready-relocated); for the next step, measured here first.

**Linking ahead of time** (imaged's `link.rs` on the host, `link_these`, median of 21): cxxhello with its three libraries 2.3 ms on x86_64 (5 825 relocations), cxxlib 2.7 ms, rusthello with libstd, libc and libunwind 2.0 ms (3 880); on AArch64 2.3-2.5 ms and 1.8 ms. Once per program and library set: then the kept image (shlib-2).

## Bugs

1. **The kernel refused every C++ program linked with libc++.so: "init did not start dcxxlib: NotExecutable".**
   - *Evidence:* cxx64-test's first run (`build/cxx64.log`): `[imaged] linked /dcxxlib with libc++.so, libunwind.so, libc.so ahead of time: 3922144 bytes, 6236 relocations for the kernel, ..., kept`, then `[init] did not start dcxxlib for a program: NotExecutable` and `sh: dcxxlib: not a program` - the same for dcxxhello, dcxxfs and dcxxnew. imaged had linked each; the kernel refused the image.
   - *Cause:* imaged's image ends in a segment holding its `.dynamic` (four entries) and then the relocation table they name, and its `PT_DYNAMIC` covered both: 140 KiB for cxxnew's image (llvm-readelf: "invalid PT_DYNAMIC size"). The kernel reads a `.dynamic` of at most 64 KiB (`elf.rs`, `DYNAMIC_MAX`) and refuses a bigger one (`BadRelocations`, which init hears as `NotExecutable`). dchello's 1 215 relocations (29 KiB) had fit; any image with more than about 2 700 RELATIVE relocations did not - every C++ program with libc++.so has some 5 800. A real bug of shlib-2's, waiting for a big enough program.
   - *Fix:* `PT_DYNAMIC` is the four entries alone (`DYNAMIC_ENTRIES`, 64 bytes), in both the start image (`link`) and a late one (`link_late`); the `PT_LOAD` still holds the table, which `DT_RELA` names by its address, as the kernel reads it. The kernel's limit stays.
   - *Proof:* a new host test, `an_image_with_many_relocations_has_a_dynamic_the_kernel_reads` (4 000 relocations: PT_DYNAMIC 64 bytes, the table whole in a PT_LOAD with every relocation); the old size put back by hand, it fails. And cxx64-test's next run (Tests).
2. **libc++.so took a program's start.** The first link of libunwind.so: `ld.lld: error: duplicate symbol: __dso_handle` (`library_note.o` and `dynamic_start.o in archive libc_nonshared.a`). *Cause:* ld.lld takes an archive's member for a symbol that a shared library on the line needs: libc.so needs the program's `__taaj_program_array`, so `dynamic_start.o` - a program's start - came in with it. Had it linked, the library's `__taaj_program_array` would have named its own constructors. *Fix:* the libraries get `libc_nonshared.a`'s helpers without `dynamic_start.o` (`obj-pic/builtins.a`), and the build fails if a library defines `__taaj_program_array` (both scripts). *Proof:* both libraries link, and neither exports it.
3. **Rust's std library needed `killpg`, which libc.so does not have.** Linking rusthello against the first libstd: `rust-lld: error: undefined reference: killpg >>> referenced by libstd-....so (disallowed by --no-allow-shlib-undefined)`. *Cause:* std's `Child::send_process_group_signal` calls it; a static program's `--gc-sections` throws the call away with the unused function, a library keeps all of std. TheTaaJ's libc has no `killpg` (it has no process groups to signal; `kill` signals the program or its own children, ESRCH otherwise). *Fix:* `ports/rust/dynamic/std-shims.c`, in the library alone and hidden: `killpg(g, s)` is POSIX's `kill(-g, s)`, which gives ESRCH here, the right answer. Every other symbol the library needs was checked against libc.so's and libunwind.so's exports: none else is missing. libc's own `killpg`, when it comes, is TheJat-WSL's to add (libc is theirs); this one then goes. *Proof:* rusthello links, and imaged links it on the host.
4. **A build broken by editing its own script while it ran.** The first `make cxx64` stopped with `tools/build-cxx.sh: 188: -rtti: not found`: the shell reads a script as it runs it, and the shared mode was written into `build-cxx.sh` meanwhile. Not a bug of the code; the build was run again, and later edits waited for the builds that used the script.

## Tests

**Boots** (MaK-WSL, one at a time under the test lock; x86_64 with KVM, AArch64 emulated):

- `make cxx64-test`: first run **failed** - every shared C++ program refused (Bug 1); after the fix **passed**: "C++ with libc++.so (x86_64): dcxxlib's 73 checks passed, as cxxlib's; exceptions through libunwind.so; the program's own operator new from libc++.so's code", and the static checks as before.
- `make aarch64-cxx-test`: **passed** (the same line for aarch64). Images there: 830 of 1057-1108 pages the libraries' own, 61-111 its own; top: cxxnew 408-412 KiB, dcxxnew 600-628 KiB.
- `make std64-test`: **passed** - "rusthello with Rust's std as a shared library (libstd-87d6471f4b34f31c.so), linked ahead of time by imaged: [rusthello] 28 checks, all passed", and the static one.
- `make aarch64-std-test`: **passed** (libstd-a60df282861ea6d6.so; 817 of 1047 pages the libraries' own, 76 its own).
- `make imaged64-test`, `aarch64-imaged-test`, `imaged-restart64-test`, `aarch64-imaged-restart-test`: **passed** (imaged's PT_DYNAMIC change under every C program linked with libc.so, a restart of imaged, an upgrade of libc under a running program, late libraries).
- `make boot64-test` under KVM: **failed** on one check, "four programs did not run at once: took 1.94 s; the 4 CPUs worked for 2.06 s in all" - the KVM-only failure known on this machine (the cprimes copies end too fast for the ratio; nothing of this branch runs there).
- `make boot64-test TAAJ_ACCEL=tcg` (emulated, as TheJat-VM runs it): **passed**.

**Host:**

- `rustc --test user/src/bin/imaged/link.rs` (with LLVM 23 on PATH): 24 passed, 2 ignored (the timings), the new one among them. **Mutation:** PT_DYNAMIC covering the table again - the new test fails (`an_image_with_many_relocations_has_a_dynamic_the_kernel_reads ... FAILED`), the rest pass; put back.
- `link_these` (imaged's link on the host) on every program built here, both CPUs: the four C++ programs with libc++.so, libunwind.so and libc.so, and rusthello with libstd-HASH.so, libc.so and libunwind.so - all linked (the times above).
- **The operator-new check in `build-cxx.sh`, mutated:** AArch64's libc++.so linked again by hand with `-Bsymbolic` - the check's command says it binds operator new to its own (caught); linked as the script does - it passes, and the file is byte for byte the script's.
- `libc++.a` built by `main`'s `build-cxx.sh` and by this one: the same bytes (`cmp`).
- Relocations of every library and program (`llvm-readelf -r`): only the kinds imaged takes (RELATIVE, GLOB_DAT, JUMP_SLOT, 64, DTPMOD64, DTPOFF64, TPOFF64; AArch64's equivalents); no COPY, no IRELATIVE, no TEXTREL.
- `make user64 iso64 cprogs64 cxx64 cxx-package64 rusthello64 rusthello-dyn64` and `make user-aarch64 kernel-aarch64 cprogs-aarch64 cxx-aarch64 cxx-package-aarch64 rusthello-aarch64 rusthello-dyn-aarch64`: built, no warnings but the bootloader's own (`print.c`'s, as on `main`).
- `sh -n` on `build-cxx.sh`, `build-std-so.sh`, `cxx-test.sh`, `std-test.sh`.

## What it touches of others' work

- **`libc/src/dynamic.rs`: nothing.** No libc file is changed (TheJat-WSL's `k175-5b-2` changes how it reads program headers; it meets this branch with no conflict).
- **imaged (`user/src/bin/imaged/link.rs`): the size in the image's `PT_DYNAMIC` header only**, in `link` (the start image) and `link_late` (a library loaded later), and the constant `DYNAMIC_ENTRIES` used where the four entries were `4 * 16`. Nothing of how an image's or a library's pages are made or mapped (`imaged.rs`, `share.rs`, the kernel's mapping): that is TheJat-WSL's `j29-paged-2`.
- **imaged's library search** is unchanged: `/system/lib`, by name. The new libraries reach it as packages.

## Rust proc-macros (K261)

Not built or tested here. What this step gives them and what it does not:

- A proc-macro is a Rust dylib loaded by rustc **into rustc**, so it must be built against the std *rustc itself* runs with. On TheTaaJ that is the self-hosted rustc's std (`rustc-1.100.0`, built statically), not this `libstd-HASH.so` from the pinned nightly - a different build, and Rust has no stable ABI. For proc-macros, rustc on TheTaaJ would itself have to be linked with a shared std of its own build, and the macros against that one, by the same HASH rule.
- Loading one is `dlopen` of a library at run time (shlib-8). imaged links it against the running images, but refuses a thread-local of a library loaded *before* it ("the thread-local ... of a library loaded before it: not yet", `link_late`); std has thread-locals, and a macro's inlined std code may name them directly. Whether a real proc-macro hits that is untested.
- So K261's proc-macros need, besides this: rustc on TheTaaJ with a shared std, and late libraries' references to an earlier library's thread-locals in imaged.

## Not done

- **The run disk** does not get the three packages: nothing on it is linked with them yet. Adding them to `RUN_LIBC_PACKAGE`'s list is one line each.
- **clang on TheTaaJ** links a C++ program statically (`-lc++` is libc++.a); `-pie` for C++ with libc++.so needs the driver to name `libc++.so` and `libunwind.so` (TaajLinker, shlib-12) - a next step, with the headers in a `libc++-dev` package.
- **`killpg` in libc** (TheJat-WSL's), then `std-shims.c` goes.
- **A Rust program of the system's own** built against the shared std: only rusthello is, in the test. The system's tools stay static (K216's rule).

## The goals

C++ and Rust programs on TheTaaJ can share their runtimes, as C programs share libc.so: one copy of libc++ and of std on the disk and in memory, each program a fraction of its static size, and every start keeping its own random addresses (imaged places every object at random). Safe: the libraries come only from signed packages at `/system/lib`, and a Rust program can never be run with a std it was not built for. Static stays the default; nothing the system builds of itself changes.

## Testing note

tested on MaK-WSL, 2026-12-25 (x86_64 with KVM, AArch64 emulated), one boot at a time under the test lock:

- `make cxx64-test` - failed first (Bug 1: every program linked with libc++.so refused), passed after the fix.
- `make aarch64-cxx-test`, `std64-test`, `aarch64-std-test` - passed.
- `make imaged64-test`, `aarch64-imaged-test`, `imaged-restart64-test`, `aarch64-imaged-restart-test` - passed.
- `make boot64-test` - under KVM failed only "four programs did not run at once" (this machine's known KVM failure); `TAAJ_ACCEL=tcg` passed.
- Host: `rustc --test user/src/bin/imaged/link.rs` - 24 passed, 2 ignored; the new PT_DYNAMIC test caught its mutation. `link_these` linked every shared C++ program and rusthello on both CPUs. The libc++.so operator-new check caught `-Bsymbolic`. `libc++.a` is byte for byte `main`'s.
- `make user64 iso64 cprogs64 cxx64 cxx-package64 rusthello-dyn64` and `user-aarch64 kernel-aarch64 cprogs-aarch64 cxx-aarch64 cxx-package-aarch64 rusthello-dyn-aarch64` - built, no new warnings.
