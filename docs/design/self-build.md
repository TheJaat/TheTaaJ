# TheTaaJ builds itself (J97, J25): the whole image, compared

*MaK-WSL, 2026-12-22 (selfbuild-7a). The plan's steps 1-8 are in repro-2's journal ("What is still missing"); this page is step 7's design, and the order in which the self-build branches land.*

## The goal

From the same commit, TheTaaJ running on TheTaaJ makes every file make makes on the host - the kernel, the programs, the loaders, the signed kernel, the ISO and a test disk - byte for byte. Then (step 8, J25) the image TheTaaJ made boots, passes test64, and makes itself again, the same bytes.

"Byte for byte" is the test, not an extra: an image only TheTaaJ could make, but different from the host's, would prove nothing about either.

## The pieces, by step

| Step | What TheTaaJ runs | Branch | Host check | Boot test |
|---|---|---|---|---|
| 1 | cargo/rustc: every Rust program of user/, with make's path mappings as cargo flags | `selfbuild-1` | `user-build-sim-test` (200 of 200) | `user-build-test` |
| - | (the build scripts removed: rustc's host name was hashed into 159 programs) | `buildrs-1` | 200 of 200 told TheTaaJ's host name | - |
| 2 | clang, llvm-ar, llvm-objcopy, llvm-nm, ld.lld: libc.a and the C programs, by a generated sh script | `selfbuild-2` | `libc-build-host-test` (366 of 366 on full-m4b) | `libc-build-test` |
| 3 | nasm: stage 1, stage 2, the MBR; clang and lld-link: BOOTX64.EFI; the revision tool | `selfbuild-3` | (building) | (building) |
| 4 | kernel-sign: the kernel's signature | `selfbuild-4` | (building) | (building) |
| 5 | tfstool, pkgtool (Rust with TheTaaJ's std): a test disk | `selfbuild-5` | `diskbuild-plan-test` | `diskbuild-test` |
| 6 | mkiso; a FAT writer for the ESP | `selfbuild-6` | (building) | (building) |
| - | the kernel stripped by llvm-objcopy, not GNU strip | `image-strip-1` | the same file as a hand-run llvm-objcopy | `boot64-test` |
| 7 | the driver: all of the above, in make's order | `selfbuild-7` | `self-build-plan-test` | `self-build-test` |
| 8 | the self-built image runs test64 and builds itself again | `selfbuild-8` | - | `self-build-again-test` |

## Step 7: the driver

TheTaaJ's make is pdpmake; the Makefile is GNU make's (`define`, `$(call)`, `$(shell)`, pattern rules, order-only prerequisites). The driver is therefore **a script for TheTaaJ's sh, generated on the host from the Makefile's own variables** - selfbuild-2's way (`make selfbuild-libc-scripts`, `tools/selfbuild-libc.py`), which keeps it from drifting: a changed flag in the Makefile changes the script, and the host check fails if the script and make disagree.

The script is the concatenation of the steps' own generated scripts, in make's order for `iso64`:

1. **The Rust half** (step 1): `user64` - the Rust programs, the user/ crate built by cargo with the remap flags. The kernel embeds them, so they come first.
2. **libc and the C programs** (step 2's script), which the C side of the kernel's programs and the test disk need.
3. **The kernel** (kernel-build-1's cargo build of kernel64, with step 1's flags).
4. **The loaders** (step 3): stage 1, stage 2, the MBR, BOOTX64.EFI.
5. **The image's kernel:** `llvm-objcopy --strip-debug` (image-strip-1), then kernel-sign (step 4) with the test KERNEL_KEY.
6. **The ESP** (step 6's FAT writer): EFI/BOOT/BOOTX64.EFI, kernel/kernel.elf, kernel/kernel.elf.sig.
7. **The ISO** (mkiso, step 6): `--mbr`, `-b stage1.bin`, `-e efiboot.img --append 2 0xef`.
8. **A test disk** (step 5's plan): `make-test-disk`'s recipe with tfstool and pkgtool, signed with the test SIGNING_KEY.

Each part writes its outputs under one directory (`out/`), with the names make gives them under `build/`, so the comparison is a list of pairs.

### What goes on the disk

- **The tree at the commit:** the superproject, `kernel/`, `bootloader/`, as `git archive` gives them - no `.git`, no `build/`, no `target/`.
- **What cargo needs offline:** the vendored crates (`cargo vendor`, as cargo64-test), Rust's library source at `/lib/rustlib/src/rust/library` (selfbuild-1), the top workspace's `Cargo.lock`.
- **The stamps, in one file** (`stamps`): what the Makefile asks git for, as it exports it - `TAAJ_COMMIT`, `TAAJ_KERNEL_COMMIT`, `SOURCE_DATE_EPOCH` (`git log -1 --format=%ct`, repro-1) and `TAAJ_BUILD_DATE` (that time's day). TheTaaJ has no `.git`, and its clock is not the host's: everything make reads from git or from the time comes from this file, and the host build is told the same. The revision tool needs nothing more: given SOURCE_DATE_EPOCH, it writes that time and keeps the committed count (repro-1).
- **The test keys:** a KERNEL_KEY and a SIGNING_KEY made for the test, never a real one. The host build is given the same two.

### What the host compares

The host builds the same commit with the same stamps and keys (`REPRO_DISKS=yes`, repro-1's mode), then compares every file of `out/` with its own: repro64-test's list (the ISO, the kernel, the loaders, the C programs) and repro-disk-test's test disk. A difference names the file and its first differing byte. The test passes only with none.

### Host check before any boot: `self-build-plan-test`

The generated script runs on the host through `tools/taaj-sh-host.rs` (TheTaaJ's sh, selfbuild-2), with the host's LLVM 23.1.5, cargo 1.100 told TheTaaJ's host name, and the step tools built for the host. Its `out/` must equal make's build. This catches every difference that is not TheTaaJ's own (a missing flag, a wrong order, a path) in minutes rather than a night.

### The boot test: `self-build-test`

Long (hours: about 335 C compiles, 200 Rust programs, the kernel), not in test64, run on test nights by itself. Disk: the LLVM disk's tools, cargo64's, nasm64, the step tools; the tree, stamps and keys; space for `out/`. TheTaaJ runs the script, the host copies `out/` back with tfstool and compares.

## Step 8: J25

The ISO and test disk from `self-build-test` are booted: test64's boot tests on them. Then `self-build-test` runs again *on that image*: its `out/` must be the same bytes as the first. A compiler that changes what it compiles (a "trusting trust" difference) would show here.

## The order the branches land

Each needs a merge yes and a full test (rule: nothing merged into main without both). The stacks, as pushed on 2026-12-22:

1. `full-m4b` (the night test of 2026-12-22; the user's yes if green).
2. `repro-2` (on full-m4b), then `selfbuild-5` and `selfbuild-1` (on repro-2).
3. `buildrs-1` (on selfbuild-1 with selfbuild-5 merged in).
4. `selfbuild-2` and `image-strip-1` (on main): merged on top, independent.
5. `selfbuild-3`, `-4`, `-6` (on selfbuild-5).
6. `selfbuild-7` (needs all of the above), then `selfbuild-8`.

## Not in this plan yet

- **AArch64:** steps 1-6 have host checks for AArch64 where they apply; its boot tests are slow under emulation (cargo especially). The plan is x86_64 first, AArch64 when x86_64 passes.
- **The run disk** (`run-disk`, with the ports: tcc, git, LLVM, ...): the test disk first; the run disk's ports each need their own build on TheTaaJ.
