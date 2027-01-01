# selfbuild-3 (J97, J25 step 3): TheTaaJ builds its own loaders - stage 1, the MBR, stage 2 and both UEFI loaders, the same bytes as make's

*Journal entry #1195 · Written on MaK-WSL, 2026-12-22. On `selfbuild-5` (c88e50da0), with `selfbuild-2` (96bceaf06) merged in first (its tools are what this step reuses); TheBootloader on repro-1's c02194a, TheKernel 7443fb2 (untouched). Step 3 of the plan in repro-2's "What is still missing" (`1190-repro-2.md`). A development day: the boot test is written and checked with `sh -n` and `make -n`, not booted. Files: `tools/selfbuild-loaders.py`, `tools/selfbuild-loader-vars.mk`, `tools/loaders-build-host-test.sh`, `tools/loaders-build-test.sh` (new), `tools/selfbuild-compare.py`, `tools/build-llvm.py`, `tools/import-llvm.sh`, `ports/llvm/lld/COFF/` (new, LLVM 23.1.5's), `ports/llvm/lld/tools/lld/lld.cpp`, `ports/llvm/UPSTREAM`, `Makefile`; TheBootloader's `config.mk` and `src/boot/stage2/stage2.ld`.*

## Why

J25 is TheTaaJ building itself to the same bytes; the image it boots starts with the loaders. The host builds them with nasm, clang, GNU ld (stage 2), lld-link (the UEFI loaders) and a C tool that writes `revision.h`. TheTaaJ has nasm (nasm64), clang and ld.lld (llvm64), but its lld had no COFF linker, stage 2 is linked by GNU ld, which TheTaaJ does not have, and `revision.h` came from `.git`, which a tree on TheTaaJ has not.

## What changed

- **lld-link on TheTaaJ** (`ports/llvm/lld/COFF/`, `lld.cpp`, `build-llvm.py`, `import-llvm.sh`, `UPSTREAM`): lld's COFF linker (LLVM 23.1.5's `lld/COFF`, 40 files from the release tarball - sha256 as `UPSTREAM` says - the same as the unpacked tree's) is in the port, and TheTaaJ's lld registers it beside the ELF linker: the program named `lld-link` links COFF, as on the host. build-llvm.py builds lldCOFF and LLVM's WindowsManifest (which it needs); MinGW, Mach-O and Wasm stay left out (`LEFT_OUT`). The libraries' common include path is unchanged (compared before and after: the same list; only lld/COFF's own directory and two libraries added), so nothing else in llvm64 is compiled again.
- **stage 2 linked the same by GNU ld and lld** (TheBootloader `src/boot/stage2/stage2.ld`): `.text`'s gaps filled with `=0x66906690` (bug 2).
- **No `.comment` in stage 2's C objects** (TheBootloader `config.mk`: `-fno-ident` in `GCC_FLAGS`; bug 3).
- **`tools/selfbuild-loaders.py`** (new): writes the loaders' build as a script for TheTaaJ's sh from the Makefile's own variables - the bootloader's, printed by `tools/selfbuild-loader-vars.mk` (a sub-make per directory: stage 1's and stage 2's NASM flags, includes, sources, `GCC_FLAGS`, the UEFI loader's `CFLAGS`, `A64_CFLAGS`, `LDFLAGS`, sources), and `TAAJ_CFLAGS`, `TAAJ_LDFLAGS`, the C library. The script:
  - builds the revision tool (`bootloader/tools/revision/revision.c`) for TheTaaJ, as the C programs are, and runs it in `bootloader/` as make does (`revision build gcc`) - with `SOURCE_DATE_EPOCH` it writes that time, UTC, and does not count up (repro-1);
  - stage 1, the MBR and the disk boot sector by `nasm -f bin`, stage 2's assembly by `nasm -f elf32`, its C by clang with `GCC_FLAGS`, all linked by `ld.lld -O0 -m elf_i386 -T stage2.ld --oformat binary`;
  - BOOTX64.EFI and BOOTAA64.EFI: `main.c`/`aarch64.c` and Monocypher by clang, `lld-link` with the Makefile's `LDFLAGS` (`-Brepro`, repro-1);
  - every command from the directory make runs it in, with the names make gives (bug 4), so even the objects' file symbols are make's.
  The stamps (`SOURCE_DATE_EPOCH`, `TAAJ_COMMIT`, `TAAJ_KERNEL_COMMIT`, `TAAJ_BUILD_DATE`) are copied into the script as `export` lines (bug 5). The generator refuses what it does not know how to write: another compiler, assembler or linker, other stage-2 link flags, another UEFI source list.
- **`Makefile`**: `selfbuild-stamps` (build/selfbuild/stamps: the commit's stamps, from the variables make exports), `selfbuild-loader-scripts` (build/selfbuild/loaders-build-x86_64.sh and -aarch64.sh: the same build, run by the PC or by AArch64 - they differ only in the revision tool's target), `loaders-build-host-test`, `loaders-build-test` (the boot); a comment at `LLVM_TOOLS`: lld is lld-link too.
- **`tools/loaders-build-host-test.sh`** (new): the bootloader's git-tracked files, the committed `revision.h` (to be written over), Monocypher, the C headers, user.ld, kernel-key.h and libc.a copied to `/var/tmp/taaj-loaders-host-test`; the script run there by `tools/taaj-sh-host.rs` (TheTaaJ's sh language) in an empty environment with LLVM 23.1.5, the port's nasm and the host's revision tool; every file compared with make's by `tools/selfbuild-compare.py` (new kinds: tool, header, nasm-bin, nasm-object, loader-object, loader); the revision tool for TheTaaJ checked a static x86_64 PIE with none of this machine's paths.
- **`tools/loaders-build-test.sh`** (new): the boot. The host test first (kept); TheTaaJ's clang, lld (as `ld.lld` and `lld-link`) and nasm in the root, clang's headers in `/lib/clang/23/include`, the tree at `/var/tmp/taaj-loaders-build`; typed: the tools' versions, `time with programs sh loaders-build.sh`; every output taken off and compared with the host's run (the tool too) and with make's. `SMP=2 MEMORY=2G`, 1500 s.

## Bugs

1. **TheTaaJ's lld could not link a UEFI loader.**
   - Evidence: `ports/llvm/lld` had `Common`, `ELF` and `tools` only, and `lld.cpp`'s `__TAAJ__` block registered one driver, `elf` - lld named `lld-link` on TheTaaJ would have said it does not know that flavour.
   - Cause: the port took what TheTaaJ needed then (ELF); the loaders were the host's.
   - Fix: lld/COFF imported and registered (What changed).
   - Proof: see the Testing note - `make llvm64 LLVM_TOOLS=lld` in a directory of its own (`LLVM_X86_DIR=build/llvm-sb3/x86_64`) compiles and links lld for TheTaaJ with the COFF linker in it.
2. **GNU ld and ld.lld wrote two stage2.bin from the same objects, 105 bytes apart.**
   - Evidence: the objects make built, linked by `ld.lld -m elf_i386 -T stage2.ld --oformat binary`: 105 bytes differ from make's (GNU ld's), every one between two objects' code. A second difference with lld's default `-O1`: it merges equal strings, GNU ld does not.
   - Cause: each object's `.text` is aligned (16 or 32); GNU ld fills the gaps with x86 NOPs (`66 90 ...`, a single `90` last where a gap is odd), lld with int3 (`CC`). GNU ld with `--traditional-format` writes the same as without.
   - Fix: the fill pattern given in the script (`=0x66906690`, a two-byte NOP, repeated) and `ld.lld -O0` in the script.
   - Proof: ld.lld -O0 with the new script writes make's stage2.bin byte for byte. make's own stage2.bin changed in 6 bytes (offsets 10240, 10944, 18768, 25040, 31056, 34928: `90` to `66`, the last byte of an odd gap, after a `ret` - never run); stage1.bin, mbr.bin, diskboot.bin, the stage 2 objects, BOOTX64.EFI and main.obj did not change.
3. **TheTaaJ's clang names itself in every object.**
   - Evidence: TheTaaJ's clang writes `.comment` "TheTaaJ clang version 23.1.5" (its `CLANG_VENDOR`), the host's "clang version 23.1.5".
   - Cause: the vendor string is on purpose (it says which clang this is); objects keep `.comment`, programs do not (user.ld, cxx.ld discard it).
   - Fix: `-fno-ident` for stage 2's C (`GCC_FLAGS`) and for the revision tool's object in the script.
   - Proof: make's ten stage 2 `.elf` objects differ from before only in `.comment` (both copies compared with `llvm-objcopy --remove-section=.comment`: the same); stage2.bin, a flat binary, never had it.
   - The same holds for selfbuild-2's `libc-build-test`, which compares the C library's objects with make's: on TheTaaJ they will carry TheTaaJ's `.comment` and make's the host's - that boot fails as it stands. Not changed here (Not done).
4. **Two NASM objects named their source "./longmode.asm"** (mine, found by the host test: 2 of 25 files, offset 244). NASM writes the name it is given into the object's file symbol; GNU make strips a leading `./` from `$<`, so make's say `longmode.asm`. Fix: the generator strips it too. Proof: 25 of 25.
5. **TheTaaJ's `sh` program cannot read a script into itself** (`.` and `source`): libc's `sh` (`libc/src/sh_system.rs`) has no `read_file` - only the interactive shell does. The host's runner (taaj-sh-host) refuses it the same way. So the stamps are copied into each script as `export` lines (checked: `export NAME=VALUE`, plain characters only, and `SOURCE_DATE_EPOCH` among them) and not sourced from `build/selfbuild/stamps`. Left for the shell's own item: `.` in scripts.
6. **The bootloader pointer went back a step on `full-m4b`.** `c519ce1e3` (full-m4b: J57's row) records TheBootloader at c7e373c, where its parent 5ae5aae00 had repro-1's c02194a - so a checkout of this stack built loaders without repro-1's `-Brepro`, `-mno-incremental-linker-compatible` and `revision.h` from SOURCE_DATE_EPOCH. This step's TheBootloader commit is on c02194a, and the pointer moves to it.

## Tests

- `make loaders-build-host-test`: "25 files the same, byte for byte (1 header, 3 nasm-bin, 2 nasm-object, 16 loader-object, 3 loader); the revision tool built for TheTaaJ".
- It can fail: the script with `-O0` taken out and run with another `SOURCE_DATE_EPOCH` (1700000000): 3 of 25 differ - revision.h at offset 195, print.elf at 1630, stage2.bin 42681 bytes against 42653, from offset 7704.
- Before and after the bootloader's two changes, every loader output compared (above, bugs 2 and 3).
- lld for TheTaaJ with the COFF linker: the Testing note.
- `sh -n` on both test scripts and both generated scripts; `make -n loaders-build-test` with its prerequisites assumed (`-o`): exit 0.

## Not done

- **The boot** (`make loaders-build-test`): for the night. What only it can show: TheTaaJ's nasm, clang, ld.lld and lld-link writing the host's bytes (the COFF linker's first run on TheTaaJ; `-Brepro` with TheTaaJ's clock, which it must not read); the revision tool running on TheTaaJ; the time - TCG, some 25 objects and four links, 1500 s.
- **AArch64**: BOOTAA64.EFI is built by the same script (and compared on the host); `loaders-build-aarch64.sh` (the revision tool for `aarch64-unknown-none`) is written but no AArch64 boot runs it; stage 1 and 2 are the PC's only.
- **selfbuild-2's `.comment`** (bug 3): `-fno-ident` in `TAAJ_CFLAGS` (make's objects would then lose theirs; the programs and libc.a's code are unchanged) or a comparison that leaves `.comment` out - the merge's call; until then `libc-build-test` cannot pass.
- **`.` in TheTaaJ's sh program** (bug 5).

## The goals

- **Self-hosting:** the first code the machine runs - the MBR, stage 1 and 2, the UEFI loaders - can now be built by TheTaaJ from the same files with the same commands, and the host checks the commands before any boot.
- **Reproducible:** two linkers giving two binaries was a reproducibility hole the host never showed, since it only ever used one; the linker script now says what goes in the gaps.
- **Microkernel:** no kernel change; the linker is an ordinary program.
- **Quality:** the script is written from the Makefile's own variables and refuses what it does not know, so a changed flag in the bootloader shows up as a refusal or a host-test failure, not a silent drift.

## Testing note

- **Host, by hand** (2026-12-22, MaK-WSL): the bootloader rebuilt with the host's LLVM 23.1.5 (`rm -rf bootloader/build/{stage1,stage2,uefi,tools}`, `make build-bootloader uefi-loader`, the AArch64 loader by its sub-make) before and after TheBootloader's two changes, every output compared (bugs 2 and 3). By hand, stage 2's objects linked three ways: GNU ld; ld.lld (-O1): differs; ld.lld -O0 with the new script: the same as GNU ld.
- **`make loaders-build-host-test`**: passed twice - before and after `-fno-ident` on the revision tool's object: "loaders-build-host-test: the script made the loaders as make does - 25 files the same, byte for byte (1 header, 3 nasm-bin, 2 nasm-object, 16 loader-object, 3 loader); the revision tool built for TheTaaJ".
- **It can fail**: the script without `-O0` and with `SOURCE_DATE_EPOCH=1700000000`: "3 of 25 differ".
- **lld with the COFF linker for TheTaaJ**: `CARGO_BUILD_JOBS=4 LLVM_JOBS=6 nice -n 10 flock <the LLVM lock> make llvm64 LLVM_X86_DIR=build/llvm-sb3/x86_64 LLVM_TOOLS=lld` - a directory of its own, so the whole of LLVM: "CXX 1833 files of LLVM (x86_64), 6 at a time", "LD lld (x86_64)", exit 0, about an hour. `bin/lld`: 54475928 bytes, a static x86_64 executable; it has the COFF linker's option table ("lld-link (LLVM option parsing)"). Its only paths of this machine are the C++ port's libunwind's and libc++abi's (selfbuild-5's bug 5), none from lld. The directory removed after.
- `build-llvm.py`'s include path compared before and after the COFF change (a script printing COMMON, PRIVATE, DIRS, LIBS): COMMON and PRIVATE the same, DIRS + `../lld/COFF`, LIBS + WindowsManifest, lldCOFF (115 to 117).
- `sh -n` on `tools/loaders-build-test.sh`, `tools/loaders-build-host-test.sh` and the two generated scripts; `make -n loaders-build-test -o iso64 -o user64 -o cprogs64 -o tfstool-rs -o llvm64 -o nasm64 -o nasm-host -o selfbuild-loader-scripts`: exit 0.
- `python3 tools/lanes-check.py`, `python3 tools/journal-check.py`: pass.
- **Not run:** any boot (a development day): `make loaders-build-test` is for the night - llvm64 again with the COFF linker (lld/COFF's 18 sources and WindowsManifest; the rest is built), then one x86_64 boot of up to 25 minutes, `SMP=2 MEMORY=2G`. Not in test64.
