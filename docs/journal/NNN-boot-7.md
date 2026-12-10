# The BIOS loader moves the kernel too (boot-7, K135's BIOS half)

*Journal entry #NNN · MaK-WSL/boot (Track D), 2026-12-10. K135 (`docs/items/era-21.md`): a relocatable kernel, placed by the loader where there is RAM. Entry 316 (`boot-3`) did the UEFI half; this is the BIOS half. Built on `main`; TheBootloader on 1cbc06d, the commit `main` points to.*

## What was missing

Since entry 316 the kernel runs wherever it is put, a whole number of 2 MiB up from its linked place in the first GiB. The UEFI loader uses that. It asks the firmware for pages at the linked place, then 2 MiB higher, and so on, or starts from a random place with `place=random`. The BIOS loader did not. It wrote every segment at its linked physical address (1 MiB and up). If the memory map (E820) said any of that was not usable, it refused the kernel: "Segment is not all in usable memory, refusing." So a PC whose firmware keeps something at 1 MiB could boot TheTaaJ by UEFI but not by BIOS. `lanes.md` listed it: "the BIOS loader still puts it at 1 MiB".

## What was done

**`load_elf64` in two passes** (`bootloader/src/boot/stage2/elf.c`).
- **The first pass** reads each program header once and checks it, with the same checks as before. It keeps the loadable ones, at most 16 (`ELF64_SEGMENTS_MAX`; TheTaaJ's kernel has four or five). A seventeenth is refused, never written past the array. The pass also finds the span and checks the entry.
- **The place, between the passes.** The kernel stays at its linked place if every segment is in usable memory there. If not, it goes to the first 2 MiB step up where they all are, as long as its end stays inside the window's gigabyte. Only a kernel all in the window is moved: an identity-mapped segment must sit at its linked address, so for one of those a hole is still a refusal. A window kernel with no room at any step is refused with "... or any 2 MiB step up". A move is said on the serial line: "The linked place is not free: the kernel moved up."
- **The second pass** reads each segment from the file to its place and zeroes its `.bss`, as before. Nothing is written until the place is found, so a refused kernel leaves memory as it was.
- `g_kernelAddress` and `g_kernelEnd` are where the kernel really is: the boot info's `KernelPhysical` and the ramdisk's place after it follow. `g_kernelVirtual` and the entry stay the linked ones.

**The window follows it** (`longmode.c`). `BuildPageTables` maps the kernel window shifted by `g_kernelMoved`, exactly as the UEFI loader maps its `g_Moved`. The identity map (0-4 GiB) is not moved.

**The kernel needed nothing.** It reads where it is from the boot info (`set_image_place`, since entry 316), whichever loader wrote it. Only the comment in `kernel/kernel64/src/arch/x86_64/mmu.rs` changed: it said the BIOS loader always puts the kernel at 1 MiB.

**No `place=random` by BIOS.** The BIOS loader's command line is the 16 bytes `fat.c` makes from `boot.state` (`slot=a`). The move is for machines that need it, not for randomness. Random placement by BIOS would need a command line read from the disk: a later step if it is wanted.

**Documentation:** chapter 2 (`documentation/02-booting.md`), section on K135, a paragraph and the placing loop; the quoted `mmu.rs` comment updated.

## How it was checked

- `make stage2-test`: **198 checks, 0 failed**. New and changed checks:
  - `moves_a_kernel_whose_place_is_taken` (`elf_test.c`): a hole at 1 MiB + 4 KiB under `good64`'s data segment. The kernel loads 2 MiB up (`g_kernelMoved == 0x200000`). Both segments' bytes are at 3 MiB. The `.bss` is zeroed and nothing past it is touched. Nothing is written at the linked place. The span handed over is 0x300000-0x303000, and the virtual addresses and entry are the linked ones. Still one read per program header and per segment.
  - The same with no hole: not moved, and nothing said.
  - 17 loadable segments: refused ("More loadable segments").
  - `refuses_a_segment_outside_usable_memory`: an identity-mapped kernel over the hole is refused. A window kernel with no room higher is refused, and writes nothing.
  - `the_window_follows_a_moved_kernel` (`longmode_test.c`): moved 6 MiB, the window's 1 MiB walks to physical 7 MiB, the low 21 bits carried. The identity map is unchanged, and the tables built again with no move are as linked.
- The ISO builds: stage 2 still fits.
- **Boot tests: for the night** (the user's rule for the day). QEMU's SeaBIOS keeps nothing at 1 MiB, so no boot moves the kernel. They show that a kernel with nothing in its way is still put and run where it is linked. The exact list:
  - `boot64-test`, `smp64-test` (BIOS boots, the ramdisk after the kernel);
  - `big64-test` (a kernel past 6 MiB, ballast checked byte by byte);
  - `la57-64-test` (the BIOS loader's other page tables);
  - `install64-test`, `ab64-test` (installed disks booted by BIOS, kernels A and B);
  - `uefi-place64-test` (the UEFI half, unchanged, for comparison).

## Testing note

- `stage2-test` (host): `moves_a_kernel_whose_place_is_taken` and `the_window_follows_a_moved_kernel` cover the BIOS loader's move (K135). No QEMU boot can move it: SeaBIOS keeps nothing at 1 MiB.
- For the night: `boot64-test`, `smp64-test`, `big64-test`, `la57-64-test`, `install64-test`, `ab64-test`, `uefi-place64-test`. They show the kernel is still put where it is linked when nothing is in the way.
- Lesson: a host test that reuses one buffer across many tests can find it sitting on an address that is now in use. `elf_test.c`'s file buffer was the 32-bit staging buffer after the 32-bit tests (Bug 1).

## Bugs

**Bug 1 (in the test, not the loader): the moved kernel was written over its own file.**
- **Evidence:** the first run of the new test failed 5 checks. The loader printed "[load_elf], Not an ELF file." for a file that `good64` had just written.
- **Cause:** `good64` allocated its buffer only `if (!file)`. The 32-bit tests before it set `file = staged`, the staging buffer at 3 MiB. So every later 64-bit test built its kernel file at 0x300000, which is exactly where a kernel moved 2 MiB up goes. The test's `set_bytes(0x300000, 0xAA, ...)` overwrote the file before it was read. The real stage 2 reads a 64-bit kernel from the disk, never from 3 MiB (`vfs.c`, K130).
- **Fix:** `good64` keeps a buffer of its own (`file64`), allocated once, and points `file` at it every time.
- **Proof:** 198 checks, 0 failed.

## What is left

- A boot that really moves the kernel by BIOS: QEMU cannot reserve memory at 1 MiB under SeaBIOS. A real PC with such a map (K1-K4), or a test hook, would show it.
- Random placement by BIOS (see above), if wanted.
- K25's rest: the C and C++ programs built position-independent.
