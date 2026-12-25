# k91-bigpages-1: the kernel's own memory in big pages (K91) - the direct map in 1 GiB pages where the CPU has them, the heap in 2 MiB pages, the image's whole 2 MiB windows; and the firmware's random bytes in the AArch64 UEFI boots and on LoongArch (K135, K25)

*Journal entry · TheJat-WSL, 2026-12-25. On `fault-cost-1` (5bce14467, itself on main 831046758). TheKernel: `k91-bigpages-1` on `fault-cost-1` (969d277). The memory lane is TheJat-WSL's (agreed with MaK-WSL, mail 552).*

## Before starting: what was there

- **K91's row** (era-16.md): done for programs (entry 271: a fault fills an empty 2 MiB window of a reservation with one big page); memory objects on 2 MiB boundaries in entry 272 (K93). "Left (checked 2026-12-12): the kernel's own memory in big pages."
- **The kernel's memory on main, read in mm.rs:**
  - the direct map was in 2 MiB pages already, 4 KiB only at a range's crooked edges - no 1 GiB pages anywhere (`PageSize` had no such size);
  - the heap was mapped 4 KiB at a time, 1 MiB per growth;
  - the image was mapped 4 KiB at a time, all of it.
- **fault-cost-1** (TheJat-WSL, unmerged): its "K91 stays" is about *programs'* big pages. Mesa writes about 28% of each 2 MiB window, and at that density one big page (~300 µs) is cheaper than the 4 KiB faults it saves (~390-560 µs). So the program-side fill policy stays as it is. That branch also has `make fault-bench64` (memuser touch, timed), which this entry measures with, so this branch is built on it. Merging this one brings fault-cost-1 with it.
- **K135 and K25's rows:** both say "Left: a virtio-rng device in the AArch64 boot tests; LoongArch('s boot path)". boot-rng-1 (entry 1053) has the reason: AAVMF offers EFI_RNG_PROTOCOL only with a virtio-rng device, and no boot test gave it one. And `boot_loongarch64.rs` never took the tree's seed. It never seeded the generator at all: it did not call `start_clock`.
- **Branches:** `boot-rng-1`, `k135-*` are merged; nothing unmerged for K91 but fault-cost-1.
- Not touched, other lanes': process.rs's page-fault fill path (k88-restart-1, j29-paged-2), the pager, the arch code of i686/armv7/s390x/mips64/sparc64.

## K91: what was built

### 1 GiB pages (paging.rs)

- `PageSize::Size1G`: a level-3 entry that is the page itself.
- `Format::giant_pages()` says where a CPU may have one:
  - **x86_64:** where CPUID 0x80000001 EDX bit 26 (Page1GB) says so. The arch code asks before the kernel's tables are made (`set_x86_giant_pages`, from `mmu::supports_giant_pages`). QEMU's default CPU model has no Page1GB; `-cpu host` on this PC has.
  - **AArch64:** with 4 KiB pages only. With 16 or 64 KiB pages a block at that level needs 52-bit addresses and would be 64 GiB or 4 TiB.
  - **RISC-V:** always; any level may be a leaf.
  - **LoongArch:** no. Its tree is walked by the kernel's own TLB refill, which knows a big page at level 2 only.
- `map` refuses a 1 GiB page elsewhere with a new `MapError::Unsupported`. That includes Sv39, whose level 3 is the root.
- `free_table` frees a leaf's frames by the level it is at, no longer "level 2 or a frame". An owned 1 GiB page goes back as its 262,144 frames.
- `translate`, `next_present` and the gdb stub's own walk already took any level.

### The direct map (mm.rs `map_giant`)

Each whole, aligned GiB of memory the map calls **usable** is one page, before the 2 MiB pages, which then skip it (`HugePageInTheWay` there means "mapped already"). `memory::layout::covered_windows` finds them. It is host-tested and takes the ranges in any order, overlapping or touching, as a UEFI map lists one stretch of RAM in many pieces.

It counts usable memory only, not everything the direct map shows. On a PC the direct map shows the whole first 4 GiB, firmware and devices included. One page must not span memory the MTRRs give different types: Intel's SDM (vol. 3A, 12.11.9) says the processor "can behave in an undefined manner" then. Usable RAM is one type throughout. So a PC's first GiB is never one page: its first MiB has the legacy holes.

### The heap (mm.rs `HeapState::grow`, `trim_heap`)

- **Growing:** wherever the heap's end is on a 2 MiB boundary, it takes a whole block of 512 frames (`allocate_block(BIG_PAGE_ORDER)`) and maps it as one big page. It does so only when the allocator has 1,024 frames to spare beyond the kernel's reserve. Otherwise, and where a big page is not 2 MiB (AArch64's 16 and 64 KiB pages: 32 or 512 MiB), it maps 4 KiB pages as before. The heap now starts with one 2 MiB page, and the boot log says the real size (`heap at ..., 2048 KiB to start`).
- **Giving back:** a big page goes back whole or not at all.
  - A free tail that begins inside a big page begins after it; the part inside goes back to the heap's free list.
  - Whole big pages are unmapped with `unmap_big` and freed with `free_block`.
  - Splitting a live big page was not an option: on AArch64, changing a block into a table under other CPUs needs break-before-make, and the rest of the window is in use.
- `mm::heap_big_pages()` counts the big pages mapped and given back. The self-test checks that the 4 MiB it allocates lies in a big page, on machines with 128 MiB or more where big pages are 2 MiB.

### The image (mm.rs `map_kernel`)

Each section's whole 2 MiB windows are one big page each, with the section's permissions. `memory::layout::big_pieces` cuts them out, host-tested. The window that holds the boot stack's guard page stays in 4 KiB pages, so the guard stays unmapped. A big page needs the bytes as far from a 2 MiB boundary as their addresses, which both x86 loaders keep (they move the image by whole 2 MiB pages, K135); the code checks this rather than assuming it.

How much that gives, by the sections' sizes:

| | text | rodata | big pages |
|---|---|---|---|
| x86_64 | 0x100000-0x1e8000 | to 0xe42000 | 6 (rodata) |
| AArch64 | 0x80000-0x13d000 | to 0xb95000 | 4 (rodata) |
| RISC-V | 0x200000-0x29d000 | to 0xbf9000 | 3-4 (rodata) |
| LoongArch | 0x200000-0x2c4000 | to 0x315000 | 0 |

The text is under 1 MiB everywhere, so it gets no big page. On x86 it starts at physical 1 MiB, where both loaders put it, so no whole 2 MiB window of it exists. Giving it one would mean a 2 MiB-aligned text and padding (see What is left).

### The boot log

One line says what was done:

    [memory] big pages for the kernel (K91): 2 of 1024 MiB in the direct map (the CPU has them), 6 of 2048 KiB in its image
    [selftest] heap: 4 big pages of 2048 KiB mapped since boot; 4 MiB of it in pages up to 2048 KiB

## K91: what the boots said

| boot | 1 GiB pages | image's 2 MiB pages | heap's big pages |
|---|---|---|---|
| quickboot64 (QEMU's CPU model, 512 MiB) | 0 (no Page1GB) | 6 | 4 |
| bigmem64, `TAAJ_CPU=host`, 4 GiB | 2 (GiB 1 and 4) | 6 | yes |
| aarch64-test plain (512 MiB at 1 GiB) | 0 (no whole GiB) | 4 | 4 |
| aarch64-test a53, reserved-high (6 GiB at 1 GiB) | 6 | 4 | 4 |
| aarch64-test 16 / 64 KiB pages | none with these pages | 0 | 0 (big page 32 / 512 MiB) |
| riscv64-test (512 MiB) | 0 | 3 or 4 | 4 |
| riscv64-test `big` (2 GiB at 2 GiB, new) | 2 | 3 | 4 |
| loongarch64-test | none (the refill) | 0 | 4 |

## K91: measured

The setup:
- `kernel/kernel64/scripts/fault-bench.sh` (fault-cost-1's `make fault-bench64`), `TAAJ_CPU=host` under KVM, 2 CPUs.
- Main's kernel (this branch's kernel sources stashed: the same tree otherwise) against this branch's, the two ISOs alternating.
- 1 GiB and 4 GiB, four boots of each kernel at each size. The 4 GiB machine has two 1 GiB pages with this branch's kernel.
- Each boot runs `memuser touch` three times. The first meets the VM's untouched memory, so the second and third runs are counted: 8 runs for each cell.

Nanoseconds a touch:

| | 1 GiB, main | 1 GiB, k91 | 4 GiB, main | 4 GiB, k91 |
|---|---|---|---|---|
| a 4 KiB page's first write, fastest | 1,394 | 1,321 | 1,377 | 1,313 |
| the same, median | 1,514 | 1,549 | 2,393 | 1,925 |
| read, then written, fastest | 2,889 | 2,520 | 2,952 | 2,867 |
| a 2 MiB page's first write, fastest | 174,197 | 145,712 | 188,369 | 183,268 |
| the same, median | 182,632 | 190,909 | 197,133 | 209,879 |

**No difference above the noise.** About 14 other lanes were building and booting on this machine meanwhile, so single runs ranged up to 5x, in both kernels alike: 4 KiB first writes from 1,313 to 7,337 ns. The fastest runs, the nearest to a quiet machine, favour the big pages by 3-16%; the medians go either way.

This is about what to expect:
- The direct map was in 2 MiB pages already, and a fault's own work is about a microsecond.
- What is new for this load is the heap's and rodata's TLB entries, and on 4 GiB two 1 GiB pages instead of 1,024 entries of 2 MiB. A fault touches a few of them.
- What the change does save is page tables: one page directory (512 entries) for each 1 GiB page, six page tables (3,072 entries) for x86's rodata, and one page table for each 2 MiB of heap.
- The work it is for - many CPUs and many GiB of memory, each touched by the kernel (copies, zeroing, the page cache) - is not something this nested VM measures well. A real PC (1 GiB pages on any CPU since 2010) is the place for that.

## K135, K25: the firmware's random bytes

**AArch64 (aarch64-uefi-test.sh).** The `uefi` and `uefi-el2` boots now have `-device virtio-rng-pci`. With it AAVMF offers EFI_RNG_PROTOCOL, and the loader puts 32 bytes in /chosen as `taaj,rng-seed` (boot-rng-1). Both boots now check:
- the loader's `random bytes from the firmware: yes`;
- the kernel's `[random] N random bytes from the firmware`.

They say `[random] 72 random bytes from the firmware, from 3 sources`: AAVMF passes QEMU's `rng-seed` (32) and `kaslr-seed` (8) on, and the loader adds its 32.

Without the device (one boot by hand, with uefi-el2's settings):
- the loader says `random bytes from the firmware: none (no EFI_RNG_PROTOCOL)`;
- the kernel says `[random] 40 random bytes from the firmware, from 2 sources`.

So the new loader check fails without the device. And the question boot-rng-1 left open is answered: AAVMF does hand QEMU's own seed on.

**AArch64 (aarch64-test.sh).** The plain boot checks `[random] ... random bytes from the firmware`. QEMU puts `rng-seed` in /chosen whenever it starts a kernel itself, so no device is needed there. No test read a `[random]` line before.

**LoongArch (boot_loongarch64.rs).** The boot now does as RISC-V's does:
- it takes the tree's seed (`take_tree_seed`, its cfg widened) after the last read through the low window and before `mm::init`. The zeroing writes through DMW0, which is cached memory and writable;
- it calls `start_clock` once the timer is found, with no real-time clock, so the generator is seeded at all.

QEMU's LoongArch `virt` does put `rng-seed` in its tree. Every loongarch64-test boot says:

    [random] 32 random bytes from the firmware
    [random] seeded from 256 timings (no random instruction on this CPU)
    [clock] no date from a real-time clock (none read on LoongArch yet): the time of day is the time since boot, from 1970

## Bugs

**None found in the old code.** Found in my own work before committing:

- *The first `big_pieces` computed `at..at + big` for the guard check even where `at + big` overflows* (a window at the very top of the addresses): a panic in a debug build. Found writing its test (the top-of-addresses case); the guard check now runs only for a whole window.
- *The first boot's self-test pattern in aarch64-test.sh expected `heap at ..., 1024 KiB to start` and `grew from 1024 KiB`.* With the heap starting on a 2 MiB page both say 2048. Found reading the scripts before booting, not by a failed boot. The kernel's line now prints the heap's real size, and the patterns take any number.
- *A hand mutant survived at first:* `GIANT` halved went unnoticed, since `translate` reads sizes from the level, not from `PageSize`. The test now checks `Size1G.bytes()` and refuses a page half a GiB off.

## Tests

- **Kernel host tests: 773 pass** (3 ignored, as before). New:
  - paging.rs: a 1 GiB page in x86_64, LA57, AArch64, Sv48 and Sv57:
    - mapped with one table less than a 2 MiB page;
    - translated with its size and flags;
    - in the way of a 4 KiB or 2 MiB page inside it;
    - found by `next_present`;
    - neither unmapped nor split as a smaller page;
    - its entry's bits as each CPU reads them;
    - refused on LoongArch, on Sv39 and on x86 without Page1GB, with no table made for it.
  - paging.rs: an owned 1 GiB page freed frame by frame, in order, with its tables.
  - layout.rs: `covered_windows` on a PC's map, AArch64's, crooked and short ranges, a UEFI map in pieces, out of order, nested and repeated, a one-page gap.
  - layout.rs: `big_pieces` on x86's rodata, a guard's window, exactly one window, less than one, the top of the addresses.
- **Hand mutants: 11, each applied alone, then restored. All 11 killed** (one after the test was strengthened, see Bugs):
  - `covered_windows`: a stretch visited twice; the end rounded up; touching ranges not joined;
  - `big_pieces`: the guard ignored; a window ending at the range's end refused;
  - `map`: 1 GiB pages not refused where the format has none;
  - x86's 1 GiB entry without bit 7;
  - `free_table`: a giant page freed as a big one;
  - LoongArch allowed 1 GiB pages;
  - `Size1G` at level 2;
  - `GIANT` halved.
- **Boots, all passed:**
  - quickboot64-test;
  - boot64-test;
  - memmanager64-test;
  - bigmem64-test, with QEMU's CPU model and with `TAAJ_CPU=host` (the two 1 GiB pages under 4 GiB of programs' memory touched, given back and run out of);
  - aarch64-test, every boot (16 and 64 KiB pages, 6 GiB, reserved memory, the fault kernels);
  - aarch64-memmanager-test;
  - aarch64-uefi-test (with the new device and checks);
  - riscv64-test (with the new `big` boot);
  - loongarch64-test.

## What is left

- **The text in big pages.** It is under 1 MiB on every CPU, and on x86 it starts at 1 MiB physical, where both loaders put the image. A 2 MiB page of text needs the text aligned to 2 MiB and padded to a whole page, as Linux does. That costs up to 1 MiB more image and changes what both loaders take. It would save about 230 4 KiB TLB entries for the kernel's code.
- **LoongArch's TLB.** The tables have 2 MiB pages, the direct map's and now the heap's and the image's, but the refill still loads each as two 4 KiB pages (`big_pair`). A refill that loads a 2 MiB page as one pair of 1 MiB halves (PS 20, in the MTLB) would give LoongArch the TLB saving too.
- **The first 2 MiB of a PC's direct map** is one 2 MiB page over the legacy holes (0xA0000-0xFFFFF), as it was before this entry. Linux maps the first MiB in 4 KiB pages. That is for real PCs: under QEMU the MTRRs make no difference.
- **Real hardware:** 1 GiB pages on a PC (Page1GB on any CPU since 2010) and on an AArch64 board.

## Testing note

Run:
- `make quickboot64-test`, `make boot64-test`, `make memmanager64-test`, `make bigmem64-test` and `TAAJ_CPU=host make bigmem64-test` - with the host's CPU model, `[memory] big pages for the kernel (K91): 2 of 1024 MiB in the direct map`;
- `make aarch64-test` - the plain boot checks the image's and heap's big pages and the firmware's random bytes; a53 checks six 1 GiB pages; 64 KiB pages check that there are none;
- `make aarch64-memmanager-test`;
- `make aarch64-uefi-test` - virtio-rng-pci: `random bytes from the firmware: yes`, `[random] 72 random bytes from the firmware, from 3 sources`;
- `make riscv64-test` - the new `big` boot, 2 GiB: two 1 GiB pages;
- `make loongarch64-test` - `[random] 32 random bytes from the firmware`;
- the kernel's host tests (`cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`).

The numbers: `TAAJ_CPU=host MEMORY=4G make fault-bench64` (MEMORY is new; 1 GiB as before without it), second and third runs.
