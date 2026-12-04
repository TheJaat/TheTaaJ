# Five-level paging, booted (arch-k205, K205 part 1)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-04. K205, "bigger pages and five levels, booted", after K162 (entry 306: page tables of any shape). Part 1 is the PC's five levels (LA57); part 2, AArch64 with 16 and 64 KiB pages, follows on this branch. Written in the day and built; its boots run in the night test, as the user asked (2026-12-04: "do the development only, we will do the testing later on at the night").*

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

None found yet: the boots are the night's.

## Part 2, stage 1: the page size as a build setting (AArch64)

- `pages-16k` and `pages-64k`, kernel features: `PAGE_SIZE` is 16 or 64 KiB on AArch64; 4 KiB without them, and always on x86_64 (a compile error says so). Both at once is a compile error too.
- `Format::AArch64.index_bits()` follows the page size, as a table is one page of 8-byte entries: 9, 11 or 13 bits.
- Built: the 4 KiB kernel as before, and the 16 and 64 KiB kernels compile. They do not boot yet: the start-up code still sets up a 4 KiB granule (TCR), 64 KiB pages with 48-bit addresses need three levels, not four, the big pages are 32 MiB and 512 MiB, not 2 MiB, and some 150 places write 4096 where they mean a page. That is stage 2.

## What is left

- K205 part 2, stage 2: AArch64 booting with 16 KiB and 64 KiB pages (above), and a boot test for each (on QEMU's `max` CPU: the cortex-a72 has no 16 KiB granule).
- User space above 128 TiB with five levels (Linux gives it to a program that asks with a hint above 47 bits). Nothing asks for it yet.

## Testing note

- `make la57-64-test`: logs `build/la57-64.log` (BIOS) and `build/la57-64-uefi.log` (UEFI), emulated, about 2 minutes each.
