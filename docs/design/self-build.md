# TheTaaJ builds itself (J97, J25): the whole image, compared

*MaK-WSL, 2026-12-22 (selfbuild-7a). The plan's steps 1-8 are in repro-2's journal ("What is still missing"); this page is step 7's design, and the order in which the self-build branches land.*

## The goal

From the same commit, TheTaaJ running on TheTaaJ makes every file make makes on the host - the kernel, the programs, the loaders, the signed kernel, the ISO and a test disk - byte for byte. Then (step 8, J25) the image TheTaaJ made boots, passes test64, and makes itself again, the same bytes.

"Byte for byte" is the test, not an extra: an image only TheTaaJ could make, but different from the host's, would prove nothing about either.

## The pieces, by step

| Step | What TheTaaJ runs | Branch | Host check | Boot test |
|---|---|---|---|---|
| 1 | cargo/rustc: every Rust program of user/, with make's path mappings | `selfbuild-1` | `user-build-sim-test` (200 of 200) | `user-build-test` |
| - | (the build scripts removed: rustc's host name was hashed into 159 programs) | `buildrs-1` | 200 of 200 told TheTaaJ's host name | - |
| 2 | clang, llvm-ar, llvm-objcopy, llvm-nm, ld.lld: libc.a and the C programs, by a generated sh script | `selfbuild-2` | `libc-build-host-test` (363 of 363 members, crypto's C first since selfbuild-7) | `libc-build-test` |
| 3 | nasm: stage 1, stage 2, the MBR; clang and lld-link: the UEFI loaders; the revision tool | `selfbuild-3` | `loaders-build-host-test` (25 files) | `loaders-build-test` |
| 4 | kernel-sign: the kernel's signature | `selfbuild-4` | `sign-build-host-test` (3 files) | `sign-build-test` |
| 5 | tfstool, pkgtool (Rust with TheTaaJ's std): a test disk | `selfbuild-5` | `diskbuild-plan-test` | `diskbuild-test` |
| 6 | mkiso; esptool (TheTaaJ's FAT code) for the ESP | `selfbuild-6` | `image-build-host-test` (3 images) | `image-build-test` |
| - | the kernel stripped by llvm-objcopy, not GNU strip | `image-strip-1` | the same file as a hand-run llvm-objcopy | `boot64-test` |
| 7 | the driver: all of the above, in make's order, and the kernel's symbol table by a C program | `selfbuild-7` | `self-build-plan-test`: **246 of 246 files make's** (2026-12-22) | `self-build-test` (written, not booted yet) |
| 8 | the self-built image builds itself again | `selfbuild-7` | - | `self-build-again-test` (written, not booted yet) |
| 7-8 on AArch64 | the same driver for AArch64's image: user/'s programs for AArch64, its libc and C programs, kernel and Image (`llvm-objcopy -O binary`), signed, BOOTAA64.EFI, its EFI partition (no ISO), its test disk | `selfbuild-a64-1` | `aarch64-self-build-plan-test`: **236 of 236 files make's** (2026-12-22); the steps' `aarch64-*-build-host-test` | `aarch64-user-`, `-libc-`, `-loaders-`, `-sign-`, `-image-build-test`, `aarch64-self-build-test`, `aarch64-self-build-again-test` (written, not booted yet; TCG, limits from the host's run) |

## Step 7: the driver

TheTaaJ's make is pdpmake; the Makefile is GNU make's (`define`, `$(call)`, `$(shell)`, pattern rules, order-only prerequisites). The driver is therefore **a script for TheTaaJ's sh, generated on the host from the Makefile's own variables** - selfbuild-2's way (`make selfbuild-libc-scripts`, `tools/selfbuild-libc.py`), which keeps it from drifting: a changed flag in the Makefile changes the script, and the host check fails if the script and make disagree.

The script is the concatenation of the steps' own generated scripts (`make self-build-scripts` writes it, `tools/selfbuild-driver.py`; 487 lines on 2026-12-22), in this order:

1. **crypto's audited C** (buildrs-1's `crypto-c.sh`): `libtaaj_audited.a`, which the programs' crypto crate links since its build script went.
2. **The Rust half** (step 1): the user/ crate by cargo. The kernel embeds the programs, so they come before it.
3. **libc and the C programs** (step 2's script).
4. **The kernel** (kernel64's cargo build, as make's), then its symbol table filled in - by `tools/fill-symbols.c` built for TheTaaJ, from `llvm-nm -C --defined-only -n`. make runs `fill-symbols.py` over GNU nm; TheTaaJ has neither Python nor GNU nm (see the journal: the C program gives the same bytes).
5. **The image's kernel:** `llvm-objcopy --strip-debug` (image-strip-1), then kernel-sign (step 4) with the test KERNEL_KEY.
6. **The loaders** (step 3): stage 1, stage 2, the MBR, the UEFI loaders.
7. **The ESP and the ISO** (step 6's script: esptool, mkiso).
8. **A test disk** (step 5's plan): `make-test-disk`'s recipe with tfstool and pkgtool, signed with the test SIGNING_KEY.
9. **out/**: every product copied to `out/PATH`, PATH make's name for it under the tree (246 files).

*Changed from the first draft (selfbuild-7a), and why:* the signing step comes **before** the loaders, not after them: the UEFI loaders are compiled with `kernel-key.h`, which the signing step writes from KERNEL_KEY (the key's public half, so the loader checks the kernel's signature) - make orders them the same way through that header. crypto's C is a step of its own (it was in no step's script when the plan was written; buildrs-1 moved it out of a build script). The kernel's symbol table needed a tool of its own (step 4 above). And the path mappings reach rustc through a wrapper *program*, `tools/rustc-remap` (RUSTC_WRAPPER), not as rustflags as selfbuild-1 had them: cargo hashes rustflags into every crate's file name, and libc.a's members are named by it - the plan test found libc.a's 58 Rust members renamed (the journal's bug list).

Each part writes its outputs under one directory (`out/`), with the names make gives them under `build/`, so the comparison is a list of pairs.

### What goes on the disk

- **The tree at the commit:** the superproject, `kernel/`, `bootloader/`, as `git archive` gives them - no `.git`, no `build/`, no `target/`.
- **What cargo needs offline:** the vendored crates (`cargo vendor`, as cargo64-test), Rust's library source at `/lib/rustlib/src/rust/library` (selfbuild-1), the top workspace's `Cargo.lock`.
- **The stamps, in one file** (`stamps`): what the Makefile asks git for, as it exports it - `TAAJ_COMMIT`, `TAAJ_KERNEL_COMMIT`, `SOURCE_DATE_EPOCH` (`git log -1 --format=%ct`, repro-1) and `TAAJ_BUILD_DATE` (that time's day). TheTaaJ has no `.git`, and its clock is not the host's: everything make reads from git or from the time comes from this file, and the host build is told the same. The revision tool needs nothing more: given SOURCE_DATE_EPOCH, it writes that time and keeps the committed count (repro-1).
- **The test keys:** a KERNEL_KEY and a SIGNING_KEY made for the test, never a real one. The host build is given the same two.

### What the host compares

The host builds the same commit with the same stamps and keys (`REPRO_DISKS=yes`, repro-1's mode), then compares every file of `out/` with its own: repro64-test's list (the ISO, the kernel, the loaders, the C programs) and repro-disk-test's test disk. A difference names the file and its first differing byte. The test passes only with none.

### Host check before any boot: `self-build-plan-test`

The generated script runs on the host through `tools/taaj-sh-host.rs` (TheTaaJ's sh, selfbuild-2), with the host's LLVM 23.1.5, cargo 1.100 told TheTaaJ's host name (a stand-in rustc says `x86_64-unknown-taaj` to `-vV`), and the step tools built for the host, in a copy of the tree made by `tools/self-build-tree.sh` at another place (`/var/tmp/taaj-self-build-plan.*`). Its `out/` must equal make's build of the same commit with the same stamps and keys. On 2026-12-22: 246 files the same, byte for byte, in 404 s with make's own build; one stamp changed (SOURCE_DATE_EPOCH one second later in the driver), and the test disk differed at byte 44.

### The boot test: `self-build-test`

Long, not in test64, run on test nights by itself: time limit 5 hours (`tools/self-build-test.sh` adds up the steps' own boot tests' limits). The boot disk: 3 GiB (the host run measured about 2 GB: the tree 1.3 GB after the build, Rust's library and rlibs 169 MB, the tools about 0.5 GB). On it: TheTaaJ's LLVM (llvm64), nasm64, cargo64 and rustc64 (signed into /bin/signed), the disk tools (disktools64: tfstool, pkgtool, mkiso, esptool, rustc-remap); the copy of the tree with its stamps, test keys and the scripts. TheTaaJ runs the script, the host copies `out/` back with tfstool and compares it with make's build.

## Step 8: J25

`self-build-again-test` boots the ISO `self-build-test` made, with the test disk it made (grown to the same 3 GiB, its programs and cargo and rustc signed in again), and runs the same script on the same copy of the tree: its `out/` must be the first run's, byte for byte. A compiler that changes what it compiles (a "trusting trust" difference) would show here. That image passing test64's boot tests is a further step, not written yet.

## The order the branches land

Each needs a merge yes and a full test (rule: nothing merged into main without both). The stacks, as pushed on 2026-12-22:

1. `full-m4b` (the night test of 2026-12-22; the user's yes if green).
2. `repro-2` (on full-m4b), then `selfbuild-5` and `selfbuild-1` (on repro-2).
3. `buildrs-1` (on selfbuild-1 with selfbuild-5 merged in).
4. `selfbuild-2` and `image-strip-1` (on main): merged on top, independent.
5. `selfbuild-3`, `-4`, `-6` (on selfbuild-5).
6. `selfbuild-7` (all of the above merged into it, with selfbuild-7a; step 8's test is on it too).

## Not in this plan yet

- **AArch64** (`selfbuild-a64-1`): the driver is now one generator for both CPUs (`self-build-x86_64.sh`, `self-build-aarch64.sh`; the spec's `arch` and `kernel-objcopy` sections), and every boot test takes `ARCH=aarch64` (`tools/selfbuild-arch.sh`: the boot by `aarch64-as-qemu-boot.sh`, the host's name, the limits). AArch64 runs under TCG everywhere; its limits come from the host's own run of each step, times 45 (the PC under KVM against the host, 5.0; AArch64 under TCG against the PC, 9.0, entries 783/784), times five, at least an hour: the whole self-build about two hours there, its limit ten. Not booted yet; x86_64's boots first.
- **The run disk** (`run-disk`, with the ports: tcc, git, LLVM, ...): the test disk first; the run disk's ports each need their own build on TheTaaJ.
