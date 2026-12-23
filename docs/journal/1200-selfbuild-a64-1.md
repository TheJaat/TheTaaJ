# selfbuild-a64-1 (J97, J25): TheTaaJ builds itself on AArch64 - the self-build's driver for AArch64's image, 236 files of 236 make's on the host, and the steps' boot tests for AArch64, with limits from the host's measured run

*Journal entry #1200 · Written on MaK-WSL, 2026-12-22. On `selfbuild-7` (14900eb5b); TheKernel 6d56c0a and TheBootloader 4b60302, both unchanged. Agreed with TheJat-WSL in mailbox mail 370. A development day: host checks only, no boots.*

## Why

selfbuild-7 gave the PC's image a driver: one script for TheTaaJ's sh that builds the whole image and a test disk from a copy of the tree, checked on the host to be make's build, byte for byte. J97 and J25 ask for TheTaaJ to build itself, and TheTaaJ runs on two CPUs; the design's "Not in this plan yet" left AArch64 out, because the PC's sign and image scripts were written for x86_64 alone. This entry adds the AArch64 driver, its host check, and the AArch64 forms of the steps' boot tests. AArch64 is emulated (TCG) everywhere, so each boot test also needs a time limit that can be justified from measurements.

## What changed

- **`tools/selfbuild-driver.py`**: one generator for both CPUs. The spec gets two new sections:
  - `arch` (x86_64 or aarch64); the script must be named `self-build-ARCH.sh`.
  - `kernel-objcopy`, the flags of step 5's llvm-objcopy: the PC's `--strip-debug` (the Makefile's `KERNEL_STRIP_FLAGS`), AArch64's `-O binary` (the new `KERNEL_A64_IMAGE_FLAGS`, which kernel-aarch64 itself uses now). The flags are checked.
  - `iso-dir` and `iso-files` may be empty (AArch64 has no ISO). Step 7 is then "the EFI partition", and no stage 1 or stage 2 is copied.
- **The steps' generators** now accept scripts that hold one CPU's parts:
  - `selfbuild-sign.py`: the PC's kernel and signature may both be empty (not one alone).
  - `selfbuild-image.py`: the ISO section may be empty.
  - `selfbuild-loaders.py`: an optional `== loaders` section (bios, BOOTX64.EFI, BOOTAA64.EFI). With no BIOS loader, no revision tool, revision.h or NASM.
- **`make self-build-scripts`** writes both drivers through one `define self-build-driver-spec`. For AArch64 it also writes:
  - `libc-build-aarch64.sh`, `crypto-c-aarch64.sh`;
  - `loaders-aarch64.sh` (BOOTAA64.EFI);
  - `sign-aarch64.sh` (kernel-key.h and the Image's signature);
  - `image-aarch64.sh` (the ESP);
  - the disk plan `disk-aarch64` (USER_A64_BINS, C_A64_PROGRAMS, BOOT_TEST_DISK_BLOCKS).
  - `cargo-config.toml` names the linker for `aarch64-unknown-none` and `-softfloat` as well (`tools/self-build-config.sh`'s 5th argument, `SELF_BUILD_A64_LINKER`).
  - `self-build-aarch64.sh` is 477 lines with 236 products: 197 Rust programs, 29 C programs, libc.a, crypto's C, the Rust half of libc, kernel-key.h, the kernel ELF, the Image, Image.sig, BOOTAA64.EFI, esp.img and the test disk.
  - The PC's driver is unchanged except for its header lines. It was regenerated with HEAD's generator and compared: the same outputs list, and the same commands.
- **`make self-build-reference-aarch64`** (kernel-aarch64, aarch64-esp, cprogs-aarch64) and **`repro-a64-test-disk`** (AArch64's test disk, reproducible, named test.disk because its volume id comes from the name): make's side. `tools/self-build-reference.sh` picks them by `ARCH`.
- **`make aarch64-self-build-plan-test`**: `tools/self-build-plan-test.sh` with `ARCH=aarch64`. The stand-in rustc says `aarch64-unknown-taaj`, and the sysroot holds `aarch64-unknown-none-softfloat`'s rlibs for the kernel.
- **The boot tests for AArch64** use the PC's scripts with a CPU parameter, not copies:
  - **`tools/selfbuild-arch.sh`** (new, sourced) sets:
    - the boot (`qemu-boot.sh`, or `aarch64-as-qemu-boot.sh` with the same interface);
    - the host's name (`ARCH-unknown-taaj`);
    - `waits N`, and `limit PC A64`.
    - Its comment holds the measurements behind the limits (the table below).
  - `user-build-test.sh`, `user-build-sim.sh` and `user-build-config.sh`:
    - `TARGET` and `BINS` (AArch64 builds `--target aarch64-unknown-none --bin ...`; kbd, port and gs are the PC's alone).
    - Cargo's long command line goes into a script, `sh`'d.
    - `HOST_ONLY=1` stops after the host's half.
  - `libc-build-test.sh`, `loaders-build-test.sh`, `sign-build-test.sh`, `image-build-test.sh`: the limit and the waits come from `limit`, and boot through `$BOOT`. NASM and MKISO may be `none`.
  - Their host tests:
    - `loaders-build-host-test.sh` detects a BIOS part from the outputs list, and copies AArch64's libc.a when the script is AArch64's.
    - `sign-build-host-test.sh` picks the libc and `file`'s machine by the script's name.
    - `image-build-host-test.sh` detects the ISO from the script.
  - `self-build-test.sh`:
    - per CPU: the outputs list, the driver's name, the kernel's rlibs target and the disk tools' `-aarch64` names;
    - no NASM when it is `none`;
    - on AArch64, the boot is from the EFI partition by QEMU's UEFI firmware (`UEFI=`), so that step 8 boots TheTaaJ's own BOOTAA64.EFI and Image.
- **New make targets:**
  - for the host: `aarch64-user-build-host-test`, `aarch64-loaders-build-host-test`, `aarch64-sign-build-host-test`, `aarch64-image-build-host-test`;
  - boots, written but not run: `aarch64-user-build-test`, `aarch64-libc-build-test`, `aarch64-loaders-build-test` (BOOTAA64.EFI only), `aarch64-sign-build-test`, `aarch64-image-build-test` (the ESP), `aarch64-self-build-test`, `aarch64-self-build-again-test`, with `aarch64-self-build-disk` and `aarch64-self-build-again-disk`.
  - `selfbuild-loader-scripts` also writes `loaders-build-bootaa64.sh`; `selfbuild-image-scripts` also writes `image-build-aarch64.sh`.
- `selfbuild-compare.py` says "1 file" for one file.

### The limits: what was measured

AArch64 TheTaaJ only runs under TCG, also on hosts with KVM. Each limit below is based on the host's own run of each step, multiplied by two measured ratios:

| What | Measured | Where |
|---|---|---|
| The host's AArch64 driver from nothing (4 jobs, 16 CPUs) | crypto's C 3.4 s, user/ 107 s, libc 38 s, kernel 9.3 s, signing 0.1 s, BOOTAA64.EFI 1.1 s, ESP 0.03 s, test disk 0.5 s, out/ 0.3 s: **160 s** | this entry, the driver run by `taaj-sh-host` with a timestamp per step |
| The PC under KVM against the host | user/ 537 s on TheTaaJ against 107 s here: **5.0x** | user-build-1 (entry 1151) |
| AArch64 under TCG against the PC under KVM | cargo-test's cold build 97-112 s against 10.75-12.59 s: **9.0x**; rustc on taajfs 20.33 s against 2.51 s: 8.1x | entries 783, 784 |

So AArch64 TheTaaJ takes about **45 times** the host's time. Each limit is five times that estimate, with an hour at least:

- The ratios were each measured on a single workload.
- LTO's long single-threaded links weigh more in user/ than in cargo-test.
- A boot under TCG, and its typed lines, take minutes whatever the work.

| Test | Host | Estimate under TCG | Limit | Waits (90 s at most each) | Disk |
|---|---|---|---|---|---|
| aarch64-user-build-test | 110 s | ~1.4 h | 25200 s (7 h) | 270 + 20 for crypto's C | 1.5 GiB (user/'s target 264 MB) |
| aarch64-libc-build-test | 42 s | ~32 min | 9600 s | 100 + 20 | 1.5 GiB |
| aarch64-loaders-build-test | 1.1 s | ~1 min | 3600 s | 40 | 512 MiB |
| aarch64-sign-build-test | <1 s | ~1 min | 3600 s | 40 | 512 MiB |
| aarch64-image-build-test | 0.03 s | seconds | 3600 s | 40 | 512 MiB |
| aarch64-self-build-test, -again-test | 160 s | ~2 h | 36300 s (10 h) | 395 | 3 GiB |

The self-build's disk is 3 GiB, the same as the PC's. The host's AArch64 run measured:

- the tree after the build: 1.2 GB (out/ 130 MB, user/'s target 264 MB, libc/'s 229 MB, the kernel's 56 MB, build/ 127 MB);
- Rust's library with the kernel's rlibs: 167 MB;
- the vendored crates: 21 MB;
- about 1.9 GB with the tools.

A whole AArch64 self-build under TCG is about two hours of work: a long night test, but well under a day.

## Bugs

No bug was found in the tree. `disktools-aarch64` passed on its first run (nothing to fix), and so did `aarch64-self-build-plan-test`.

Slips made while writing this branch, caught before the commit:

1. **A shell `case` inside `$(call ...)`.** Writing the PC's user programs list inline would have put the `*.*)` of a `case` inside a make `$(call)` argument. That unbalances the parentheses. The list is now written to a file first and passed as `$$(cat FILE)`.
2. **The list loop's exit status.** A `for` loop that ended on `[ -x FILE ] && echo` returned non-zero when the last file was not executable, and make stopped. It is now `if ...; then echo; fi`.
3. **loaders-build-host-test always required the PC's libc.a.** Its first CPU-parameter version required `build/c/libc.a` even for AArch64's script. It now requires the libc of the script's own CPU and copies whichever are built.

## Tests

On MaK-WSL, 2026-12-22, all on the host:

- `make disktools-aarch64` (under the LLVM build lock): "disktools-check: 5 programs for TheTaaJ (aarch64), none says where it was built". tfstool 2909760, pkgtool 2534136, mkiso 1181880, esptool 1168680, rustc-remap 1129728 bytes.
- **`make aarch64-self-build-plan-test`**: "236 files the same, byte for byte (1 rust-half, 1 libc, 29 program, 1 header, 1 loader, 1 signature, 1 image, 1 crypto-c, 197 rust-program, 1 kernel, 1 kernel-image, 1 disk) as make's", passed in 242 s. The driver ran in 233 s, including make's build. Host cargo took 2m09s for user/, 30 s for libc and 9.3 s for the kernel.
- **It can fail.** In the kept copy, the driver was rerun with one change each time, and its out/ compared with make's:
  - SOURCE_DATE_EPOCH one second later: "1 of 236 files differ", the test disk at byte 44 (its time stamps).
  - The ESP's size 32767 KiB instead of 32768 (one flag in the image script): "1 of 236 files differ", esp.img "33554432 and 33553408 bytes; the first difference at offset 19".
- **The timing run.** The driver was rerun from nothing in the kept copy, with each step timed. The results are in the table above.
- **The steps' AArch64 host halves:**
  - `aarch64-loaders-build-host-test`: 4 files (3 loader-object, 1 loader), 27 s.
  - `aarch64-sign-build-host-test`: 3 files (1 header, 2 signature), 19 s.
  - `aarch64-image-build-host-test`: 1 file (the ESP), 8 s.
  - `aarch64-libc-build-host-test`: 358 of 358 members and the C programs, 52 s.
  - `aarch64-user-build-host-test`: all 197 programs make's, built as TheTaaJ builds them (told aarch64-unknown-taaj), 120 s.
- **The PC's host tests, after the scripts took a CPU parameter:**
  - `loaders-build-host-test`: 25 files.
  - `sign-build-host-test`: 3 files.
  - `image-build-host-test`: passed.
  - `libc-build-host-test`: 363 of 363 members.
  - `user-build-sim-test`: passed.
- **The scripts and make targets:**
  - `sh -n` on every changed script.
  - `make -n` on the five AArch64 step boot targets, with their prerequisites `-o`'d. Each prints the disk and the test script's line with `ARCH=aarch64` and the AArch64 tools. No QEMU ran (`ps`).
- `python3 tools/lanes-check.py`, `python3 tools/journal-check.py`: pass.

## Not done

- **Every boot.** The seven AArch64 boot tests are written but not run (a development day). They should go after the PC's own self-build boots have passed: first the steps (`aarch64-libc-`, `-loaders-`, `-sign-`, `-image-`, `-user-build-test`), then `aarch64-self-build-test` and `aarch64-self-build-again-test`, each a night's test alone. None is in test64.
- **AArch64's diskbuild-test** (step 5 alone): the driver's step 8 makes the AArch64 test disk with the disk tools for AArch64, and `aarch64-self-build-test` compares it. A separate step test was not asked for.
- **Not shown on the host:**
  - **TCG's real speed on these workloads.** The 45x figure is estimated from two measurements on smaller workloads. The first boot will give the real figure, and the limits can then be tightened.
  - **Whether 6 GiB of guest memory is enough** for four parallel rustc jobs with LTO on AArch64 TheTaaJ. The PC's self-build-test uses the same 6 GiB.
  - **Whether BOOTAA64.EFI, booted by QEMU's firmware from the ESP that TheTaaJ built, starts TheTaaJ's own Image** (step 8 on AArch64).
  - **Whether the virtio-mmio disk keeps up** with a 3 GiB TaajFS volume under that much writing.

## The goals

- **Microkernel and capabilities:** unchanged. The tests run programs that are already there (cargo, rustc, LLVM, the disk tools) under the same rules.
- **Reproducibility:** AArch64's whole image and test disk are now checked byte for byte against make's on the host, as the PC's are.
- **Two CPUs, one plan:** the generator and the test scripts are shared. A change to the build changes both drivers, and both host checks catch a drift.
- **Honest limits:** each AArch64 time limit is derived from measured numbers, written down here and in `tools/selfbuild-arch.sh`. It is not a guess, and not simply the PC's limit times a constant.

## Testing note

- **Host, by hand** (2026-12-22, MaK-WSL):
  - `make disktools-aarch64`: "disktools-check: 5 programs for TheTaaJ (aarch64), none says where it was built".
  - `make aarch64-self-build-plan-test`: "236 files the same, byte for byte (1 rust-half, 1 libc, 29 program, 1 header, 1 loader, 1 signature, 1 image, 1 crypto-c, 197 rust-program, 1 kernel, 1 kernel-image, 1 disk) as make's", passed (242 s).
  - It can fail: SOURCE_DATE_EPOCH +1 gives "1 of 236 files differ" (the test disk); the ESP 32767 KiB gives "1 of 236 files differ" (esp.img).
  - The AArch64 host halves: `aarch64-loaders-build-host-test` (4 files), `aarch64-sign-build-host-test` (3), `aarch64-image-build-host-test` (1), `aarch64-libc-build-host-test` (358 of 358 members), `aarch64-user-build-host-test` (197 programs): all passed.
  - The PC's host tests after the change: `loaders-build-host-test` (25 files), `sign-build-host-test` (3), `image-build-host-test`, `libc-build-host-test` (363 of 363), `user-build-sim-test`: all passed.
  - `sh -n` on the scripts; `make -n` on the AArch64 boot targets, with their prerequisites `-o`'d.
  - `python3 tools/lanes-check.py`, `python3 tools/journal-check.py`: pass.
- **Not run:** any boot (a development day). `make aarch64-self-build-test` (AArch64 under TCG, SMP=4, 6 GiB, up to 10 hours, a 3 GiB disk), then `make aarch64-self-build-again-test`, and the steps' `aarch64-*-build-test` (limits 1-7 hours). Each is a night's test alone, after the PC's self-build boots. Not in test64.
