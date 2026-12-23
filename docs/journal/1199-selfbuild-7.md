# selfbuild-7 (J97, J25 steps 7 and 8): TheTaaJ builds itself - one generated script for its sh builds the PC's whole image and a test disk from a copy of the tree, and on the host, by TheTaaJ's sh language, it is make's build, 246 files of 246, byte for byte

*Journal entry #1199 · Written on MaK-WSL, 2026-12-22. On `buildrs-1` with `full-m4b`, `selfbuild-6` (and so selfbuild-3, -4, -5), `selfbuild-2`, `image-strip-1` and `selfbuild-7a` merged in; TheKernel 6d56c0a (unchanged), TheBootloader 4b60302 (on 4d611c3). Steps 7 and 8 of the plan in repro-2's "What is still missing", designed in `docs/design/self-build.md` (selfbuild-7a). A development day: the host check is run and passes; the two boot tests are written and checked with `sh -n` and `make -n`, not booted. Files: `tools/selfbuild-driver.py`, `tools/self-build-{tree,config,reference,plan-test,test}.sh`, `tools/fill-symbols.c`, `tools/rustc-remap/` (all new), `tools/rustc-remap-flags.sh`, `tools/selfbuild-{compare,sign,loaders}.py`, `tools/crypto-c.sh`, `tools/libc-build-{host-,}test.sh`, `Makefile`; TheBootloader's `tools/revision/revision.c` and `src/boot/stage2/Makefile`.*

## Why

Steps 1 to 6 each showed that TheTaaJ can run one part of make's build and get make's bytes: the Rust programs (selfbuild-1, buildrs-1), libc and the C programs (selfbuild-2), the loaders (selfbuild-3), the signatures (selfbuild-4), a test disk (selfbuild-5), the EFI partition and the ISO (selfbuild-6). Each was checked alone, from make's own build of the parts before it. J97 and J25 ask for the whole: from one commit's tree, TheTaaJ makes everything make makes for the image - nothing taken from the host's build - and it is make's, byte for byte. Step 7 is the driver that runs the steps in order from nothing but the tree; step 8 boots what it made and builds again.

## What changed

- **The merges** (each `selfbuild-7: X merged`): full-m4b (cdef7cbf5, clean), selfbuild-6 (b40a1c32c), selfbuild-2 (ef25f2f1b, clean), image-strip-1 (9b96a437a), selfbuild-7a (d9c7882e1, clean). The conflicts, each kept both sides:
  - `Makefile`: `tfstool-rs:`'s prerequisite (buildrs-1's crypto C archive) beside selfbuild-6's `ESPTOOL` block; the user-build-sim-test block beside selfbuild-2's libc-build sections. image-strip-1's `KERNEL_STRIP` (llvm-objcopy) is used by iso64 and big64, and selfbuild-4's sign script signs the already stripped `build/iso64/kernel/kernel.elf`, so no GNU strip is left on either side.
  - `bootloader`: the two sides' commits were not in this clone; fetched, the gitlink set to 4d611c3 (selfbuild-6's).
  - `docs/items/era-25.md` (J97) and `docs/items/thejat-vm.md` (J25): one row each, both sides' segments kept; `docs/who-does-what.md`: both rows.
- **`make self-build-scripts`** writes, into `SELF_BUILD_SCRIPTS` (default `build/selfbuild/self-build`), everything the copy of the tree needs to build itself at `SELF_BUILD_PLACE` (default `/var/tmp/taaj-self-build`): the stamps; crypto's C script for that place; libc's and the loaders' scripts and output lists (selfbuild-2, -3); the PC's sign and image scripts (selfbuild-4, -6, x86_64 only); the test disk's plan (selfbuild-5's `diskbuild-plan.sh`, its program directories removed: the driver fills them from its own build); CARGO_HOME's `config.toml` and the path mappings (`remap-flags`); and the driver, `self-build-x86_64.sh` with its `.outputs`.
- **`tools/selfbuild-driver.py`** (new) writes the driver from a spec the Makefile prints (its sections are the Makefile's variables: the place, the user programs, the kernel's cargo and ELF, TAAJ_CFLAGS and TAAJ_LDFLAGS, the steps' scripts and output lists, the ISO's files, the disk's programs). The driver, 487 lines, in this order (the design's, but for the changes below):
  1. crypto's audited C (`crypto-c.sh`);
  2. user/ by cargo;
  3. libc and the C programs (selfbuild-2's script);
  4. the kernel by cargo in kernel/kernel64, then its symbol table: `tools/fill-symbols.c` compiled for TheTaaJ with TAAJ_CFLAGS and libc.a, run on `llvm-nm -C --defined-only -n`'s listing;
  5. `llvm-objcopy --strip-debug`, then the sign script (kernel-key.h, the signature);
  6. the loaders' script;
  7. stage 1 and stage 2 into the ISO's tree, then the image script (esptool, mkiso);
  8. the test disk's programs from steps 2 and 3, then its plan (`make-disk.sh`);
  9. `out/`: each of the 246 products copied to `out/PATH`, PATH make's own name for it.
  Written for TheTaaJ's sh: no `.`, no `mkdir -p` (a function makes each level), each command's arguments within one 16 KiB message (the long lists through `@` files, as selfbuild-2's), the stamps as `export` lines. Tools by variable (`CLANG`, `LLD`, `NM`, `OBJCOPY`, `CARGO`, `TFSTOOL`, `PKGTOOL`, `FILL_SYMBOLS`), with TheTaaJ's paths as defaults.
- **`tools/self-build-tree.sh`** (new): the copy, as TheTaaJ gets it - `git archive` of the superproject at HEAD and of both submodules at the commits it records (it refuses a tree that differs from HEAD, a submodule not at its gitlink, and scripts written at another commit); Rust's library at the place's `rust/library`; the standard library's crates.io crates as `vendor/NAME-VERSION` (from host-tools' rustc 1.100.0 vendor); the scripts in `tree/build/selfbuild/self-build`, the stamps, the test kernel key; `home/config.toml` and `home/remap-flags`.
- **`tools/self-build-config.sh`** (new): CARGO_HOME's configuration - crates.io replaced by the vendored crates, TheTaaJ's lld as the linker - and the path mappings, a `FROM=TO` a line, from `tools/rustc-remap-flags.sh` (now with `FORMAT=lines`).
- **`tools/rustc-remap/`** (new, std Rust): `rustc-remap RUSTC ARGS...` runs rustc with the mappings read from `TAAJ_RUSTC_REMAP`, each as `--remap-path-prefix`: make's `rustc-remap.sh` as a program, since TheTaaJ runs no shell script as a program. The driver names it in `RUSTC_WRAPPER`, which overrides the crates' own wrapper - the copy of the tree is git's, unchanged. Built for TheTaaJ by `disktools64` (`DISK_TOOLS`), for the host by `make rustc-remap`. Why a wrapper and not rustflags: bug 6.
- **`tools/fill-symbols.c`** (new): kernel64's `scripts/fill-symbols.py` as a C program for TheTaaJ (bug 4).
- **`tools/self-build-reference.sh`** (new): make's side - a KERNEL_KEY and a SIGNING_KEY made for the test (`kernel-sign keygen`, `pkgtool key`), make's build with them (`make self-build-reference`: iso64, cprogs64, the AArch64 UEFI loader, which the loaders' script makes too), the reproducible test disk (`repro-test-disk REPRO_DISKS=yes`), the scripts for the given place; each of make's 246 products copied to `WORK/make/PATH`.
- **`make self-build-plan-test`** (`tools/self-build-plan-test.sh`, new): the reference; the copy at `/var/tmp/taaj-self-build-plan.XXXXXX/place`; the driver run there in an empty environment by `taaj-sh-host` (TheTaaJ's sh language, selfbuild-2) with LLVM 23.1.5 (host-tools), cargo 1.100.0 with a stand-in rustc that says `x86_64-unknown-taaj` to `-vV` and gives the copy's sysroot (Rust's library as TheTaaJ has it), the awk, nasm, tfstool, pkgtool, esptool, mkiso, rustc-remap, revision tool and kernel-sign built for the host, and fill-symbols built for the host; then every product compared (`tools/selfbuild-compare.py`, its new kinds `crypto-c`, `rust-program`, `kernel`, `kernel-image`, `disk`). `KEEP=1` keeps the directory.
- **`make self-build-test`** (`tools/self-build-test.sh`, new; a boot, not run): make's side by the reference script, for TheTaaJ's place; a 3 GiB test disk (`self-build-disk`) with cargo, rustc and the disk tools signed in; on it the tools at the paths the driver names (clang, ld.lld and lld-link as links to lld, llvm-ar, -objcopy, -nm, nasm at the root; rust-lld in rustlib; cargo, rustc, tfstool, pkgtool, mkiso, esptool, rustc-remap in /bin; clang's headers; the kernel's rlibs), Rust's library, and the copy at `/var/tmp/taaj-self-build`; typed: `time with programs sh build/selfbuild/self-build/self-build-x86_64.sh`. The host takes `out/` back with tfstool and compares every file. SMP=4, 6 GiB, 5 hours (the steps' own boot tests' limits added up: user 4200 s, libc 6000, kernel 1500, loaders 1500, sign 900, image 600, disk 1500, crypto 900 - 17100 s; 18000 s with room). Its run is kept in `build/self-build.log.run`.
- **`make self-build-again-test`** (step 8; a boot, not run): the ISO and test disk the first run made (the disk grown to 3 GiB, its programs, cargo, rustc and the disk tools signed in with the test's key); the same script on the same copy; its `out/` compared with the first run's.
- **TheBootloader** (4b60302): the revision tool writes `headers/revision.h` only when its text changes, and stage 2's objects depend on it again (bug 7).
- **Fixes for the merges** (7d1c6ddc2): bugs 1 and 3.

## Bugs

1. **The libc-build tests could not link after the merge.**
   - Evidence: `make libc-build-host-test`: "could not find native static library `taaj_audited`".
   - Cause: selfbuild-2's test was written before buildrs-1, which moved crypto's audited C out of a build script into its own step (`tools/crypto-c.sh`, build/crypto-c/ARCH); the copy the test builds had no such archive.
   - Fix: `libc-build-host-test.sh` writes crypto's C script for its copy, runs it by TheTaaJ's sh language and checks its archive is make's, then builds libc; `libc-build-test.sh` (the boot) does the same on TheTaaJ (its own step, ten waits).
   - Proof: "363 of 363 members, every file make's".
2. **The loaders' host test failed on stale objects.**
   - Evidence: `make loaders-build-host-test`: stage 2's objects 5400 bytes against the script's 5096, first difference at byte 32.
   - Cause: bootloader/build was built at 10:33, before selfbuild-2's `-fno-ident` reached the loaders' flags; make rebuilds on a changed source, not on changed flags. Not a bug in the tree: in any fresh build the two agree.
   - Fix: `rm -rf bootloader/build` (not `make clean`), the test again.
   - Proof: "25 files the same".
3. **`-fno-ident` twice in the loaders' and sign scripts.**
   - Evidence: the generated scripts had it twice once selfbuild-2 put it in TAAJ_CFLAGS.
   - Cause: selfbuild-3 and -4 added it themselves, before selfbuild-2 was merged.
   - Fix: `selfbuild-loaders.py` and `selfbuild-sign.py` no longer add it, and fail if TAAJ_CFLAGS does not have it.
   - Proof: the scripts have it once; `loaders-build-host-test` and `sign-build-host-test` pass.
4. **The kernel's symbol table needs Python and GNU nm.**
   - Evidence: kernel64's build ends with `fill-symbols.py`, reading `nm -C` (binutils); TheTaaJ has neither.
   - Cause: written for the host only.
   - Fix: `tools/fill-symbols.c`, the same rules in C, reading LLVM's nm. llvm-nm -C differs from GNU nm in one thing measured: 114 local functions named with a suffix ` (.llvm.N)` (and data ` (.0.llvm.N)`), which GNU nm does not show; the program drops it. It keeps the Python's other rules as they are, down to `kind in "Tt"` taking an empty kind.
   - Proof: make's kernel with its symbol block blanked, filled by the Python and by the C program: both make's kernel again (1738 functions); and the plan test's kernel is make's.
5. **The signing step must come before the loaders** (a change from the design). The UEFI loaders are compiled with `kernel-key.h`, which the sign script writes from KERNEL_KEY. The design put signing after the loaders; the driver signs first, as make's dependencies do.
6. **Cargo hashes remapping rustflags into crates' file names: libc.a was not make's.**
   - Evidence: the plan test's second run: 4 of 246 files differ, among them both libc.a's - "the members are not the same list (58 and 58): number 2 is c-76155e46344bc3c5.c.7453a8948bd1e443-cgu.0.rcgu.o and c-fe1e6bc6652458df...". The crate `c` built in the copy with the config's rustflags: `extra-filename=-fe1e6bc6652458df`; without them: `-76155e46344bc3c5`, make's.
   - Cause: selfbuild-1 gave the path mappings as rustflags in CARGO_HOME's configuration, and its journal said cargo leaves remapping rustflags out of every hash. It leaves them out of `-C metadata` (so the code and the programs, named without a hash, were make's - 200 of 200), but not out of the unit's file name, `-C extra-filename`. A static library's members are named by it.
   - Fix: the mappings through a wrapper, which cargo does not hash: `tools/rustc-remap`, a program, in `RUSTC_WRAPPER`; CARGO_HOME's configuration has no rustflags. `rustc-remap-flags.sh`'s comment says what was wrong.
   - Proof: the crate through rustc-remap: `-76155e46344bc3c5`, and its libc.a `cmp`s the same as make's; the plan test's third run: 246 of 246.
7. **A stage2.bin made at one commit kept that commit's build time.**
   - Evidence: the same run: `stage2.bin`, both 42681 bytes, first difference at 42155 - make's said "11:04:43", the copy's "11:53:11", the time of HEAD's commit; so the ISO too (byte 440 onward).
   - Cause: stage 2's Makefile left `revision.h` out of print.c's dependencies, since the revision tool rewrote it at every build (the count went up), which would rebuild stage 2 each time. Since repro-1 a build given SOURCE_DATE_EPOCH (the Makefile always gives the commit's) writes the commit's time - so after a new commit the header changed and stage 2 was not built again.
   - Fix (TheBootloader 4b60302): the revision tool writes the file only when its text differs ("headers/revision.h is unchanged"), and the dependency is back.
   - Proof: `make build-bootloader` twice: nothing built the second time; with `SOURCE_DATE_EPOCH=1797000000`: print.c compiled, stage2.bin linked; at the commit's again: both again. The header's text is the old tool's, byte for byte, given the same input (compared with and without SOURCE_DATE_EPOCH). The plan test's third run: stage2.bin and the ISO make's.
8. **The plan test once copied a tree that was not HEAD** (mine, in the test): I edited the Makefile while the first run went on, and the tree tool refused ("the tree differs from HEAD - commit first"). The plan test now checks that before make's build, and the tree tool checks the scripts' stamp is HEAD's.

## Tests

- **After the merges, host checks**: `paths-check` ("none of 205 files says where it was built"); `user-build-sim-test` (200 programs the same, told TheTaaJ's host); `libc-build-host-test` (363 of 363 members); `loaders-build-host-test` (25 files); `sign-build-host-test` (3 files); `image-build-host-test` (3 images); `diskbuild-plan-test` (test.disk 33554432 bytes the same); `repro-disk-test`: all pass.
- **`make self-build-plan-test`** (third run): "the driver built the PC's image and a test disk from a copy of the tree at another place, by TheTaaJ's sh language and the tools TheTaaJ runs (in 404 s, make's build included): 246 files the same, byte for byte (1 rust-half, 1 libc, 29 program, 2 header, 3 nasm-bin, 3 loader, 1 signature, 2 image, 1 crypto-c, 200 rust-program, 1 kernel, 1 kernel-image, 1 disk) as make's (176488 KiB in out/)".
- **It can fail**: in the kept copy, the driver's `SOURCE_DATE_EPOCH` one second later and the driver run again (38 s, cargo's work kept): "test.disk: both 33554432 bytes; the first difference at offset 44"; "1 of 246 files differ". (The other steps' scripts carry their own stamp lines, so this stamp reaches the disk only.)
- **Sizes for the boot disk**, measured in the plan test's copy (`du`): the tree 335 MB before the build, 1.3 GB after (user/'s target 273 MB, libc/'s 232 MB, the kernel's 64 MB, build/ 162 MB, out/ 173 MB); Rust's library and the rlibs 169 MB; the vendored crates 21 MB.
- **`make disktools64`**: "disktools-check: 5 programs for TheTaaJ (x86_64), none says where it was built" - rustc-remap 1066960 bytes.
- `sh -n` on the five new scripts; `make -n self-build-disk`, `make -n self-build-again-test` and `make -n self-build-test` with the prerequisites assumed (`-o`). The last runs `tools/self-build-reference.sh` under `-n` (its line names `$(MAKE)`, so make runs it): its makes printed only, and it stopped, as it should, finding no scripts.

## Not done

- **The boots**: `self-build-test` and `self-build-again-test`, and the steps' own (user-build-test, libc-build-test, loaders-build-test, sign-build-test, image-build-test, diskbuild-test, kernel-build-test). What only a boot shows: cargo, rustc (through rustc-remap), clang, lld, nasm and the disk tools running on TheTaaJ for hours, with four jobs, in 3 GiB of TaajFS; TheTaaJ's sh running the 487-line driver; that TheTaaJ's own LLVM and rustc give the host's LLVM's and rustc's bytes (the steps' boot tests check that part by part); the time it takes. Step 8 shows that the image TheTaaJ made builds the same bytes again.
- **The self-built image through test64's boot tests** (J25's middle part).
- **AArch64**: the driver is the PC's (the sign and image scripts are written for x86_64 alone; `disktools-aarch64` builds rustc-remap for AArch64 too, not run today). The plan: x86_64's boot first.
- **The run disk** and its ports (tcc, git, LLVM, ...): each needs its own build on TheTaaJ.
- make's build with the test keys (`self-build-plan-test`, `self-build-test`) leaves `build/iso64`, the ISO and the UEFI loaders with those keys until the next `make iso64` with the tree's own, which puts its own back (`kernel-key` rewrites kernel-key.h when the key changed, and iso64 signs every time). Nothing to do, but worth knowing before booting that ISO for something else.

## The goals

- **Microkernel, capabilities**: nothing in the kernel changed; the driver runs as an ordinary program with the names `with programs` gives it.
- **Reproducible, so checkable**: the whole image is now one script's output, compared file by file with make's; a difference names the file and the byte.
- **TheTaaJ builds itself** (J97, J25): every product of the PC's image, from the tree alone, by the steps TheTaaJ runs - shown on the host, ready for the boot.

## Testing note

- **Host, by hand** (2026-12-22, MaK-WSL): after the merges, `paths-check`, `user-build-sim-test`, `libc-build-host-test` (after bug 1's fix: "363 of 363 members"), `loaders-build-host-test` (after `rm -rf bootloader/build`: "25 files"), `sign-build-host-test`, `image-build-host-test`, `diskbuild-plan-test`, `repro-disk-test`: all passed. fill-symbols: the blanked kernel filled by the Python and by the C program, both make's. The crate `c`'s extra-filename with and without the rustflags and through rustc-remap (bug 6). `make build-bootloader` at the commit's epoch, at another, and back (bug 7).
- **`make self-build-plan-test`**: "246 files the same, byte for byte (1 rust-half, 1 libc, 29 program, 2 header, 3 nasm-bin, 3 loader, 1 signature, 2 image, 1 crypto-c, 200 rust-program, 1 kernel, 1 kernel-image, 1 disk) as make's", "self-build-plan-test passed" (404 s).
- **It can fail**: SOURCE_DATE_EPOCH one second later in the driver: "selfbuild-compare: 1 of 246 files differ", the test disk at byte 44.
- **`make disktools64`**: "disktools-check: 5 programs for TheTaaJ (x86_64), none says where it was built".
- `sh -n tools/self-build-tree.sh tools/self-build-config.sh tools/self-build-reference.sh tools/self-build-plan-test.sh tools/self-build-test.sh`; `make -n self-build-disk`, `make -n self-build-again-test`, `make -n self-build-test -o tfstool-rs -o cargo64 -o llvm64 -o nasm64 -o disktools64 -o build/tools/kernel-sign`.
- `python3 tools/lanes-check.py`, `python3 tools/journal-check.py`: pass.
- **Not run:** any boot (a development day): `make self-build-test` (x86_64, SMP=4, 6 GiB, up to 5 hours, a 3 GiB disk) and then `make self-build-again-test` (the same, on the image the first made) are a night's tests alone. Not in test64.
