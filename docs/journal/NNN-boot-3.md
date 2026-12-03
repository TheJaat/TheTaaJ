# A kernel that runs where it is put, programs at random places, and installed disks that boot by BIOS (K135, K25, K132/K134)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-03. The user's list of 2026-12-03 (the branches left from 2026-12-02's, in the order agreed): the third, after `sched-contexts-2`, on which it is stacked.*

## Why

Three things the boot lane had left half done:
- **K135, a relocatable kernel.** The PC's kernel ran only at physical 1 MiB, where it was linked. A loader could put it nowhere else - not where the firmware has room, not at a random place. Entry 255 left it out: a mistake in a loader is a machine that does not boot, and it wanted a step of its own with the boot tests watched.
- **K25's rest: programs' code and data at random places.** Entry 255 made the stack and the memory random, but every program was linked at 4 MiB and loaded there: an attacker who finds a way to write past a buffer still knew where all the code was.
- **K132 and K134 by BIOS.** An installed disk (`install`, K12) keeps its kernels on the EFI system partition, A and B with `boot.state` (K132). Only the UEFI loader could read it. On a PC with only a BIOS, an installed disk did not boot at all (entry 257: "the stick stays the way to run TheTaaJ").

## What changed

### K135: the kernel runs where the UEFI loader puts it (x86)

- **The kernel learns where it is** from the boot info's `kernel_physical` and `kernel_virtual` (`arch::mmu::set_image_place`, the first thing after the boot info is read). The difference is `IMAGE_DELTA`: what `kernel_physical(virtual)` subtracts. Until now it was a constant.
- It must be a whole 2 MiB step up from where it was linked, within the first GiB: the kernel's window is mapped with 2 MiB pages. Anything else stops the boot with a message saying so.
- **The UEFI loader** (`main.c`) asks the firmware for the kernel's pages at the linked place, then 2 MiB higher, and so on, and maps the window's page directory with that offset (`g_Moved`). It says "(moved N MiB up)" when it moved it.
- **`place=random` on an entry's command line** starts from a random place instead: `rdtsc`, and `rdrand` where the CPU has it, mixed (splitmix). About 500 places in a 1 GiB machine.
- The kernel reports it: "moved N MiB up from where it is linked (K135)".
- **Not moved:** the BIOS loader's kernel, which stays at 1 MiB. AArch64's was already relocatable (entry 053).

### K25: programs at random places

- **Programs are built position-independent:** static PIEs (`ET_DYN`), `relocation-model=pie` in `user/.cargo/config.toml`. On AArch64 the linker is also asked for `-pie --no-dynamic-linker`: that target's rustc links a fixed executable even with a PIE relocation model (bug 4). `user.ld` names a `PT_DYNAMIC` header and places `.rela.dyn` and the symbol tables in the constants and `.dynamic` in the data.
- **The kernel's loader places them** (`elf.rs`, `process.rs`). For an `ET_DYN` program:
  - it chooses a random page in 1 TiB from 4 GiB: 2^28 places for a program of 4 KiB pages, more coarsely if a segment asks for a larger alignment, at most 2 MiB;
  - it moves the image there (`Image::place`): segments, entry, program headers;
  - **it writes the relocations itself**, page by page as it fills them. Only `R_*_RELATIVE` relocations are done ("the image's address plus this"). Anything else is refused: a dynamic linker (`PT_INTERP`), shared libraries (`DT_NEEDED`), other relocation forms (`REL`, `RELR`, the PLT's), a symbol to look up, a relocation outside the image or across 8 bytes.
- **No code in the program for it:** a program starts with every pointer right, as before. Pointers in read-only segments (`.init_array`, vtables) are fixed too and stay read-only, which Linux's static PIEs cannot have.
- **A page with relocations is a copy.** It is not the sealed file's own frame (J29): it differs from the file.
- **The headers a program asks for** (`PROGRAM_HEADERS`) carry the moved addresses. So libc needs no load address: `dl_iterate_phdr`'s `dlpi_addr` stays 0, and the TLS template is found where it is. Crash reports name the real ranges.
- **`aslr=off`** on the kernel's command line puts every program where it was linked (4 MiB), and the stack and memory where they always were: the same addresses every run, to debug by. The kernel says so at boot.
- **Programs linked for a fixed address** (the C programs, through `TAAJ_LDFLAGS`) load as before, at 4 MiB.
- **The ASLR self-test** now also loads `hello` eight times and wants its code at more than one place, each in its range: "8 places for its code".
- **The debugger's test** read code at the fixed 0x400000. `debug`'s `x` now takes `pc`, as `break` did, and the test reads at the stopped thread's pc.

### K132/K134 by BIOS: an installed disk boots without UEFI

```text
  sector 0      protective MBR, with mbr.bin's code; at 0x1B0: 34
  sectors 1-33  the GPT
  sectors 34-37 diskboot.bin: stage2's place and length written into it
  sectors 38-   stage2.bin (about 30 KiB)
  sector 2048   the EFI system partition (FAT): \kernel\kernel.elf (A),
                kernel-b.elf (B), boot.state; \EFI\BOOT\BOOTX64.EFI
  then          TaajFS
```

- **The disk's stage1, `diskboot.asm`:**
  - a BIOS loads sector 0, and `mbr.bin` (the stick's MBR code, unchanged) loads 2 KiB from the sector written at 0x1B0;
  - on an installed disk that is `diskboot.bin`, not the CD's stage1 that finds stage2 in ISO 9660;
  - it reads stage2 from the sectors after its own and starts it as the CD's stage1 does;
  - it leaves "TAAJDISK" at 0x4F0, the BIOS's area for programs to talk through. stage2 reads it and wipes it, so a restart from a CD does not find it.
- **stage2 reads FAT** (`fat.c`):
  - it finds the GPT's EFI system partition by its type, then reads FAT12, 16 or 32 with long names;
  - it reads runs of clusters one after another on the disk in one BIOS call, so the 4 MiB kernel is not a call per cluster;
  - it follows `boot.state` as the UEFI loader does. **The rules are one header now, `abstate.h`, used by both loaders:**
    - a try is taken off before the kernel boots, and written first;
    - a try never marked good is forgotten;
    - the kernel gets `slot=a` or `slot=b`;
  - it says the same lines as the UEFI loader, on the screen and the serial port.
- **The one write:** `boot.state`, rewritten in place in its first cluster by `int 13h` function 43h (`bios_write`, beside `bios_read` in `stage2.asm`). Its size never changes, so FAT's own tables are not touched - as the UEFI loader relies on too.
- **When a kernel cannot be loaded**, stage2 now says so on the serial port too: "[stage2] cannot load the kernel".
- **Where the boot code goes:** `taajfs::partition::bios_boot`, shared by:
  - `install`, which writes it when `/boot` has `mbr.bin`, `diskboot.bin` and `stage2.bin` (the Makefile's `put-boot` now puts them there). It then says "(UEFI or BIOS)".
  - `tfstool bios DISK MBR STAGE1 STAGE2`, for an existing GPT disk.

### The PC's EFI image: 8 MiB

`efiboot.img` (the CD's and the stick's EFI system partition) was 4 MiB and the kernel 4.10 MB, with the loader beside it. PIE programs carry their relocations, and the programs built into the kernel took it to 4.24 MB: "Disk full" (bug 1). It is 8 MiB now, as AArch64's and `big64-test`'s are.

## How I checked it

On MaK-WSL, under the test lock (KVM for the PC):

| Test | Result |
|---|---|
| `uefi-place64-test` (new) | four UEFI boots: the linked place, then `place=random` at 0x3b300000, 0x36500000, 0x26900000 - each passed the memory self-test and got to idle |
| `boot64-uefi-test`, `uefi-menu64-test`, `ab64-test`, `big64-test`, `smp64-test` | passed with K135 |
| host tests, `elf.rs` | 16 passed: a movable program placed and its pointers fixed, what it needs refused when the kernel does not do it, alignments, a fixed one not movable |
| `boot64-test`, `debug64-test` | passed with every program position-independent: "8 places for its code" |
| `thread64-test`, `aarch64-thread-test` | passed after bug 2's fix: K100's share over 6.1 s, 7623 : 7321 (PC); over 9.3 s, 472664 : 474191 (AArch64) |
| `aarch64-test` | passed after bug 4's fix |
| host tests, `taajfs` | 150 passed, with `bios_boot`'s |
| a hand-made A/B disk, by SeaBIOS | B tried, `slot=b`, marked good by the running system: `good=b try=- left=0` |
| `ab64-test` | passed: the four UEFI boots as before, then by SeaBIOS - A tried and marked good (`good=a try=- left=0`), B broken: tried, "[stage2] cannot load the kernel", `left=0`; then A by itself |
| `install64-test` | passed: install wrote "the BIOS loader, before the first partition" and said "(UEFI or BIOS)"; the installed disk booted by UEFI, then by SeaBIOS - `slot=a`, the installer's files and the one written on the installed system read |
| `smp64-test`, `uefi-place64-test` | passed again with the new stage2 (the CD's BIOS path) |

## Bugs

**1. `iso64` failed: "Disk full", copying the kernel into `efiboot.img`.**
- **Cause:** the image was 4 MiB. The kernel had been 4.10 MB beside an 18 KB loader, close to full, and position-independent programs (built into the kernel) added their relocation tables and page alignment: 4.24 MB.
- **Fix:** 8 MiB, as the AArch64 and big-kernel images.
- **Proof:** `boot64-test` and the UEFI tests built and passed.

**2. `thread64-test`: "the two share programs did not run side by side for a second (K100)", three runs in a row - with position-independent programs and without.**
- **Evidence:**
  - The log: the shell echoed "threadcheck share", then nothing until `share 3` had finished its four seconds; then " 1".
  - A trace (`trace`, K139) during the step: a key went from `kbd` through `display` and `term` to the shell in about 5 ms, and nothing waited behind the busy threads. But the keys came 200-290 ms apart.
  - The harness types a key by a new QMP connection (about 80 ms on an idle QEMU), then a 50 ms pause: "threadcheck share 1" takes up to 4-6 s.
- **Cause:** the check (from `sched-contexts-2`) needed the second program to start within three seconds of the first, and typing it took about that long. It passed there when typing was quick.
- **Fix:** each program counts for ten seconds, not four (`threadcheck.rs`).
- **Proof:** 6.1 s side by side on the PC, 9.3 on AArch64; the shares were equal.

**3. `uefi-place-test.sh`, as first written, waited for `big64-test`'s line.** It wanted "[test] big image: ... byte for byte", which only the `big-image` kernel prints. It now checks the memory self-test's lines instead: the kernel's own frames found where it was put, and code read-only and data not runnable in its own tables.

**4. `aarch64-test` panicked: "ASLR: code out of its range: 0x4003f8".**
- **Cause:** on `aarch64-unknown-none-softfloat` rustc links a fixed executable even with `relocation-model=pie`: an `ET_EXEC` at 4 MiB with an empty `PT_DYNAMIC`. The new self-test caught it, as it should.
- **Fix:** `-pie --no-dynamic-linker -z text` for that target's links.
- **Proof:** `hello` is `ET_DYN` with 15 `R_AARCH64_RELATIVE`; `aarch64-test` passed.

**5. Old, found by the BIOS A/B test: a kernel stage2 could not load hung it silently.**
- **Evidence:** `ab64-test`'s `bios-broken` boot, kernel B a 21-byte file that is no kernel. The log ended at "trying kernel B" - neither the new "[stage2] cannot load the kernel" nor the old screen message came, and the machine sat until the test gave up.
- **Cause:** `ErrorLoadingKernel` and `ELFParseLoadingError` are jumped to from 32-bit protected mode, but sat in `stage2.asm` after `PrepareToJumpToReal`'s `BITS 16`. So they were assembled as 16-bit code, and the CPU ran those encodings as 32-bit instructions: never the message, a hang or a crash. Every failed kernel load since stage2 became 32-bit has done this. A CD's kernel never fails to load, so nothing showed it.
- **Fix:** `BITS 32` before them.
- **Proof:** `ab64-test`'s `bios-broken` boot says "[stage2] cannot load the kernel", and the test passed.

**6. Found at the merge with main (2026-12-03): `swapd` no longer linked.**
- **Evidence:** building `user` with main merged in (for the night test): "rust-lld: error: relocation R_X86_64_32S cannot be used against symbol 'br_aes_ct64_ctr_vtable'; recompile with -fPIC", for `swapd`.
- **Cause:** while this branch waited, main got K183 (`crypto-2`): `swapd` seals its pages with the `crypto` crate, which carries BearSSL's C code, built with `-fno-pic` for TheTaaJ. This branch's K25 links every Rust program as a static PIE, and fixed-address code cannot be relocated. Neither side was wrong alone; git saw no conflict.
- **Fix:** `crypto/build.rs` builds the C code `-fPIE` for TheTaaJ's targets (a small fix in `crypto`'s files, rule 11; said in who-does-what.md). Position-independent code links into the fixed-address C programs too (libc and net carry `crypto` as well).
- **Proof:** `user` builds for the PC and for AArch64; `crypto`'s host tests pass; the night test runs the rest.

**7-9. Found by the night test of 2026-12-03 (stacked on `sched-5` and `sched-contexts-2`): three tests this branch had not been run against.** All three failed the first try and are deterministic; I had not run `stage2-test`, `log64-test` and `aarch64-test` on the branch's last commits before it was queued - the lesson: a branch is queued after its whole `make test64`, not after the parts its last change seemed to touch.
- **7. `stage2-test` did not link.**
  - **Evidence:** "undefined reference to `g_commandLine`" from `longmode.c:304`, linking the stage 2 host tests.
  - **Cause:** K132/K134's BIOS half (TheBootloader a9e7ca2) gave stage 2 a kernel command line: `fat.c` defines `g_commandLine`, `longmode.c` hands it to the kernel. The host tests include `longmode.c` whole, and not `fat.c` (which reads the disk through the BIOS).
  - **Fix:** `tests/longmode_test.c` defines it, empty - what a disk with no boot.state gives.
  - **Proof:** `make stage2-test`: 181 checks, 0 failed.
- **8. `aarch64-test`: the kernel image passed 8 MiB.**
  - **Evidence:** the reserved-high boot found "1566701 frames free of 1835008 (6119 MiB)", where 6120 to 6127 were allowed; on `sched-contexts-2`, the boot before, 6120 - and the bitmap after the image moved from 0x405a8000 to 0x405c8000, 128 KiB on.
  - **Cause:** K25 links every program as a static PIE, its relocations (`.rela.dyn`) in its file, and the kernel's image carries the programs. The check allowed the image and the bitmap 8 MiB.
  - **Fix:** 16 MiB, with the reason in the script's comment, beside K115's (when it was 4).
  - **Proof:** the failing log's line is inside the new window (6112 to 6127); the night test runs the boot again.
- **9. `log64-test`: peek's program was looked for at 0x400000.**
  - **Evidence:** "peek's report did not give its memory"; the report said "0x00052340b000-0x00052340d000 r-x its program".
  - **Cause:** K25 puts a program at a random place; the check still wanted the fixed 0x400000 of before.
  - **Fix:** any address, with a comment saying why.
  - **Proof:** the new pattern matches the failing log's two reports; the night test runs it again.

The same try's `boot64-test` failure ("the last line typed did not run", then "the screen is not what the display painted") came while this session built `shell-1` at nice 19 outside the test lock; it is for the retry to say whether it was that load (the lesson of entry 283: big builds go under the lock while test64 runs).

## What is still missing

- **C and C++ programs** are still linked for 4 MiB. Their objects and libc are built for a fixed address. Making them PIE is a build change across the C toolchain (`TAAJ_CFLAGS`, libc, libc++), and the kernel already loads them.
- **The BIOS loader's kernel** stays at 1 MiB (K135 is the UEFI loader's), and the BIOS loader has no menu (K133).
- **The kernel's own random place** is chosen by the loader, 2 MiB at a time, in the first GiB: tens of bits, not Linux's.
- **A BIOS loader that cannot write `boot.state`** (a read-only disk) does not try the new kernel, as UEFI's.

## Testing note

- `uefi-place64-test` (new):
  - "a relocatable kernel (K135): at its linked place ... with place=random at ..." - the kernel booted where the UEFI loader put it.
- `[selftest] aslr: ... N places for its code` (`boot64-test`, `aarch64-test`): programs' code at random places.
- `ab64-test`'s last line:
  - "by BIOS too: A tried and marked good, B broken and given up on after one try, A booted by itself" - the A/B rules by the BIOS loader.
- `install64-test`'s last line:
  - "... and by BIOS too" - an installed disk boots without UEFI.
