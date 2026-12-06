# Five-level paging, and AArch64's bigger pages (arch-k205, K205)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-04. K205, "bigger pages and five levels, booted", after K162 (entry 306: page tables of any shape). Part 1 is the PC's five levels (LA57); part 2 is AArch64 with 16 and 64 KiB pages. Written in the day and built; its boots run in the night test, as the user asked (2026-12-04: "do the development only, we will do the testing later on at the night").*

## What was missing

Entry 306 taught the page-table code every shape: four levels of 512, five (x86_64's LA57, RISC-V's Sv57), three (Sv39). But nothing booted with five. The kernel made every tree in `Format::NATIVE`, a constant (four levels on a PC), and neither loader ever switched LA57 on. A PC with five-level paging - Intel since Ice Lake's servers, and QEMU's "max" CPU - ran with four, and 128 TiB of address space where it could have 64 PiB.

## What was done

**When:** whenever the CPU has it (CPUID leaf 7, ECX bit 16), as Linux does. The loader decides, because only it can: CR4.LA57 can change only while paging is off. The kernel finds it set or not and follows.

**The BIOS loader** (`stage2/longmode.c`, `longmode.asm`): above the PML4 it already builds, a fifth table whose first and last entries both point at that PML4. The identity map and the kernel window are then where they were, now as 57-bit addresses. `EnterLongMode` sets CR4.LA57 next to PAE, before it turns paging on. It says `[longmode] five-level paging (LA57)`.

**The UEFI loader** (`uefi/la57.h`, new): UEFI runs the loader in long mode, where paging is always on. So the loader leaves long mode for a moment, as Linux's EFI stub does:
- **Before ExitBootServices:** the fifth table and a page below 4 GiB, and a 448-byte trampoline copied into that page with its own GDT and stack. The loader's own image and stack may be above 4 GiB, which 32-bit code cannot reach. The trampoline's addresses are filled in there, as the kernel's trampoline for the other CPUs does.
- **After ExitBootServices:**
  1. CR4.PCIDE off (clearing paging with it set is a fault).
  2. A far return to a 32-bit code segment: compatibility mode.
  3. Paging off. Long mode becomes inactive; EFER.LME stays set.
  4. CR4.LA57 on, CR3 = the five-level root.
  5. Paging on: long mode again.
  6. A far return to the 64-bit segment, RDI = the boot info, and the jump to the kernel.

  It says `five-level paging (LA57)`. With no memory below 4 GiB for it, it says so and boots with four.

**The kernel:**
- **Format at boot:** `Format::native()` replaces the constant where trees are made (`PageTables::new`). `mm.rs` reads CR4 (`mmu::five_levels()`) before making the kernel's first tree, and says `[memory] page tables of 5 levels (X86_64La57)` or `of 4 levels (X86_64)`.
- **Layout:** nothing else moves. Every kernel address (the direct map, the window, the KPTI part) is in the root's last entry at either depth, and user space stays 47 bits (128 TiB), as on Linux without a hint: `abi::USER_END` and its checks are unchanged.
- **The other CPUs:** they start in real mode and turn paging on themselves (`smp.rs`'s trampoline). It used to set CR4 to PAE alone. It now takes the boot CPU's PAE and LA57 bits from a new field, `ap_trampoline_cr4`. Without it, a second CPU would walk the five-level root as four and crash on its first instruction after paging.
- **The proof:** a self-test maps a page at 0xFF00_0000_0000_0000 - not even a valid address with four levels - writes it, reads it through the direct map, and unmaps it: `[selftest] paging: five levels - a page at 0xff00000000000000 mapped, written, read through the direct map, unmapped`.

**AArch64:** `mmu::five_levels()` is false; nothing changes there in part 1.

## How it will be checked (the night test)

- **`la57-64-test`** (new, in `make test64`): this host's CPU (i7-13620H) has no LA57, so KVM cannot run it. It is emulated (TCG) on QEMU's `max` CPU, 2 CPUs:
  - by BIOS: the loader's line, `page tables of 5 levels`, the five-level self-test, `2 CPUs awake`, and the whole boot as `smp64-test` checks it (`check-boot.sh`);
  - by UEFI, the same with the UEFI loader's line;
  - and smp64-test's ordinary 2-CPU boot must say `page tables of 4 levels (X86_64)`.
- Every other test boots QEMU's default CPU (no LA57) and stays on four levels. The tests that ask for `-cpu max` (the random-instruction and vector tests) get five levels when emulated and four under KVM: both shapes, from the same tests.
- Done in the day: everything builds - both loaders, both kernels, the ISO - and the kernel's host tests compile. The UEFI trampoline was read back from the built object: offsets as meant (GDT at 0x78, GDTR 0x98, the fields 0xa8-0xb8, stack top 0x1c0), and the 32-bit part uses only encodings that are the same in both modes.

## Bugs

None found in the day: the boots are the night's. The first night test found two for this part - the five-level check on a line sent to the screen only, and the /boot disks too small for this kernel: Part 2's Bugs, 3 and 4.

## Part 2, stage 1: the page size as a build setting (AArch64)

- `pages-16k` and `pages-64k`, kernel features: `PAGE_SIZE` is 16 or 64 KiB on AArch64; 4 KiB without them, and always on x86_64 (a compile error says so). Both at once is a compile error too.
- `Format::AArch64.index_bits()` follows the page size, as a table is one page of 8-byte entries: 9, 11 or 13 bits.
- Built: the 4 KiB kernel as before, and the 16 and 64 KiB kernels compile. They do not boot yet: the start-up code still sets up a 4 KiB granule (TCR), 64 KiB pages with 48-bit addresses need three levels, not four, the big pages are 32 MiB and 512 MiB, not 2 MiB, and some 150 places write 4096 where they mean a page. That is stage 2.

## Part 2, stage 2: AArch64 booting with 16 and 64 KiB pages

**The shapes.** A table is one page of 8-byte entries, so each level resolves 9, 11 or 13 bits. For 48-bit addresses:
- 16 KiB: four levels, the top one with only two entries.
- 64 KiB: three levels, the top being level 1, with 64 entries.
- Neither may map 1 GiB in one entry. The biggest block is at level 2: 32 MiB or 512 MiB (`aarch64::BLOCK_SIZE`).
`Format::levels()` and `Format::index()` now follow from the address width (`va_bits`) and `index_bits`. The top table's index is masked to the bits that are left. A host test of each shape passed.

**The registers.**
- `translation_control` sets TG0 and TG1, the granule fields in TCR, for the page size. The two fields number the same sizes differently.
- The image header's bits 1-2 say the page size, for a loader that looks (`HEADER_FLAGS`).

**The start-up code** (`arch/aarch64/entry.rs`). The 4 KiB tables are as they were. For the bigger pages:
- First, a check that the CPU has the granule (`ID_AA64MMFR0_EL1`; the 4 KiB and 64 KiB fields say "no" with 0xF, the 16 KiB field with 0). A cortex-a72 has no 16 KiB pages; such a CPU stops at once, not with a MMU translating nonsense.
- The low mapping, which the kernel uses until its own tables take over: one level 2 table of blocks, mapped to themselves, covering the same two GiBs as before - the image's and the device tree's.
- The high half: the image is mapped page by page from level 3 tables, not by blocks. A loader puts the image 2 MiB-aligned plus 512 KiB, for any page size (Linux's rule too), and that is not 32 or 512 MiB.
- 64 MiB of image can be mapped with 16 KiB pages, 512 MiB with 64 KiB. The image is about 6 MiB; a bigger one stops at once rather than run unmapped.
- The early device window is the last GiB of the same level 2 table: 32 blocks of 32 MiB, or 2 of 512 MiB. `map_early_device` now shares a block between devices that are in the same one. With two slots it has to: on QEMU's virt machine, every early device is in one 512 MiB block.
- The symbols were checked in the built images. The device window starts at `boot_l2_high + 2016 * 8` (16 KiB) and `+ 8190 * 8` (64 KiB).

**Stacks.**
- A kernel stack slot is 64 KiB, or two pages when that is more (128 KiB with 64 KiB pages): a guard page and at least one page of stack (`mm::STACK_SLOT`).
- The exception vectors decide "the stack ran out" with one `tst` of the stack pointer. Its mask now follows from the slot and a margin of two pages, at most half the slot (`vectors::OVERFLOW_MARGIN`): 0xe000 with 4 KiB pages (as before, asserted), 0x8000 with 16 KiB, 0x10000 with 64 KiB.
- The boot stack and the overflow stack have the same shape. Their places in the built images were checked.

**Big pages** (K90, K91, K93):
- `memory::addr::BIG_PAGE_SIZE`, `BIG_PAGE_FRAMES` and `BIG_PAGE_ORDER` follow the page size: 2 MiB with 4 KiB pages, 32 or 512 MiB with the bigger ones. `PageSize::Size2M` is that size whatever it is; the name is the common case's.
- The frame allocator's biggest order is raised above a big page's, so one can be had at all.
- The direct map is still rounded to 2 MiB steps, as it always was. Inside that, a big page goes wherever one fits whole, and pages everywhere else. Rounding out to 512 MiB would map memory that is not there - a device's registers among it - as ordinary cached memory, which the CPU may read ahead at any time.

**The image's parts.** `linker-aarch64.ld` aligns text, constants, data and `.bss` to the page size, which `build.rs` passes in as `KERNEL_PAGE`. Each part is mapped with its own permissions, so no page may hold two.

**Places that took a page for 4 KiB.** A search of everything built for AArch64 found these, and they now use `PAGE_SIZE`:
- user mapping placement and guards (`regions.rs`);
- the random stack range: 64 MiB, not 2^14 pages;
- the memory reserve floor (`account.rs`);
- the ramfb framebuffer's frames;
- the crash record's place;
- the heap-trim self-test;
- the MSI-X table cut out of a BAR (`devices.rs`);
- a program's stack size, rounded to a page.
The GIC's ITS counts its memory in 4 KiB pages whatever the kernel's; `its_memory` converts that to kernel pages rather than allocate 4 or 16 times as much.

The hardware's own 4 KiB units stay as they are:
- PCI config space (ECAM) and bridge I/O windows;
- the GIC's frames and ITS tables;
- the TLBI operand, `PAR_EL1`, and the MSI address.

**A device's registers stay its own.** A driver maps its BAR, or its ports, in whole pages.
- **Ports:** with bigger pages, a 4 KiB slot of ports would hand a driver another device's ports with its own. The I/O slot is now a page (`pci::IO_SLOT`), and so is the legacy first page. With 16 KiB pages that leaves three I/O BARs. With 64 KiB pages the whole port space is one page, so no I/O BARs at all: only memory BARs, which every modern device has.
- **Memory BARs** are placed at least a page apart (`place_bar`), also with 4 KiB pages. That matters for a BAR smaller than 4 KiB, which QEMU's devices don't have.

**Programs.** AArch64 programs were linked for 4 KiB pages: text, constants and data each start on a new 4 KiB page. A kernel with 16 or 64 KiB pages could not give each its own permissions, since they share its pages. Linking for 64 KiB the ordinary way pads every file by up to 60 KiB, which is why it was turned off. Now:
- `user.ld` and `cxx.ld` move the address to the next 64 KiB boundary between segments and keep its place inside a 4 KiB page. The file needs no padding.
- This applies when the link defines `TAAJ_SEGMENT_SPACING`. Every AArch64 link does: the Makefile's, Cargo's, `put-llvm.sh`'s, and `clang-test.sh`'s for the compiler on TheTaaJ.
- The kernel's loader copies segments in, so a segment's file offset need only agree with its address within 4 KiB.
- The AArch64 programs got smaller (a test file: 13,224 bytes as before, 5,056 now). `init`: text at 0x400000, constants at 0x420cf8, data at 0x430d88.
- x86 programs are not changed.

**Not yet:** programs that tcc builds on TheTaaJ are still laid out for 4 KiB pages. They run under the 4 KiB kernel only, until tcc is taught the same spacing.

**Built in the day:**
- the AArch64 kernel with 4, 16 and 64 KiB pages, and the x86 kernel;
- the kernel's host tests: 333 passed;
- every AArch64 program.

## Bugs

None found in a boot yet: the boots are the night's. The places above are the bugs a kernel with bigger pages would have had. The two that touch the 4 KiB kernel too, kept as fixes:
- `map_early_device` now shares a block that is already mapped.
- Memory BARs are placed at least a page apart.

**Found by the first night test (2026-12-06, on main with boot-4 merged; both tries).** The bigger pages' boots ran for the first time:
1. **`pages-16k` booted fine and was failed by the test.** The check wanted `[memory] ... frames free of 393216`, the count of 4 KiB frames; with 16 KiB pages the kernel rightly said 98304. Every later line was then "not found", as the check reads in order. Fixed in `aarch64-test.sh`: `PAGE_KIB` per boot, the frames counted in the kernel's own page, and the highest free frame's window from it too.
2. **`pages-64k` panicked in the frames self-test:** "no free block for a big page". A big page is 512 MiB with 64 KiB pages, and the boot had 512 MiB of memory - with the kernel in it, no such block can be free. The kernel was right to stop; the test gave it too little. Fixed: the 64 KiB boots have 2 GiB (`MEMORY=2G`), so the self-test takes and gives back a real 512 MiB block.
3. **`la57-64-test` failed on a line the BIOS loader never sends to the serial port.** `[longmode] five-level paging (LA57)` is `boot_print`'s, which writes the screen only; the kernel's own lines in the same log said five levels, and the page at 0xff00000000000000 was mapped. The check is gone: CR4.LA57 can be set only with paging off, so a kernel with five-level tables proves the loader switched it on.
4. **`ab64-test` and `install64-test`: "put: no free blocks".** Their 16 MiB disks hold every program and `put-boot`'s loader and kernel; with this branch's kernel 42 blocks were left and `stage2.bin` did not fit. They are 24 MiB now (`BOOT_PUT_DISK_BLOCKS`).
Proof, in MaK-WSL's sched tree: `make la57-64-test ab64-test install64-test aarch64-test` all passed - the 34 AArch64 boots among them, `pages-16k` with "32320 frames free of 98304 (505 MiB)" and `pages-64k` with "32646 frames free of 49152 (2040 MiB)" and the frames self-test passed.
`aarch64-keys-test` failed once and passed on its retry (the C library's timer checks, as on arch-k207's night).

## What is left

- User space above 128 TiB with five levels (Linux gives it to a program that asks with a hint above 47 bits). Nothing asks for it yet.
- tcc's programs with their segments 64 KiB apart (above).

## Testing note

- `make la57-64-test`: logs `build/la57-64.log` (BIOS) and `build/la57-64-uefi.log` (UEFI), emulated, about 2 minutes each.
- `aarch64-test`: four new boots, logs `build/aarch64/pages-16k.log`, `pages-16k-el2v3.log`, `pages-64k.log` and `pages-64k-el2v3.log`. Each is the whole boot check, four CPUs, plus `[memory] page tables of 4 levels (AArch64), pages of 16 KiB` or `of 3 levels ... 64 KiB`. 16 KiB runs on QEMU's `max` CPU; 64 KiB runs on the cortex-a72 and on `max`. The two images are built by the script (`Image-pages-16k`, `Image-pages-64k`).
- The `[memory]` line now ends with the page size, `, pages of 4 KiB` on every other boot. `la57-64-test`'s checks match its start.
