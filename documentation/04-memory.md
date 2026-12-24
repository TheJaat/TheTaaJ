# 04. Memory

This chapter follows memory through TheTaaJ from the bottom up: the physical frames of RAM and the allocators that hand them out, the page tables that turn a program's addresses into those frames, the kernel's own heap, the memory objects through which programs share pages, and then everything the kernel does to make memory cheap and safe for big programs: memory taken only when touched, `mprotect`, copy-on-write, a shared page of zeros, a TLB that survives a switch, separate tables against Meltdown, random addresses, limits and a signal before memory runs out, a pager, swap, and a page cache shared between programs. Read [01-overview](01-overview.md) first for the shape of the system, and [02-booting](02-booting.md) and [03-x86_64-cpu](03-x86_64-cpu.md) for how the CPU arrives in the kernel with paging already on. Threads and how a CPU switches between them are in [05-threads-and-scheduling](05-threads-and-scheduling.md); handles and rights, which decide who may map what, are in [07-ipc-and-capabilities](07-ipc-and-capabilities.md); the file service that fills shared file pages is in [10-storage-and-file-systems](10-storage-and-file-systems.md); `malloc` from C's side is in [12-the-c-library](12-the-c-library.md); the speculation side of separate tables is also in [16-security](16-security.md); the AArch64 differences are gathered in [17-aarch64-and-portability](17-aarch64-and-portability.md).

The code lives in a few places. The pure logic, tested on the host, is in the kernel's library crate: `kernel/kernel64/src/memory/` (addresses, the frame allocator, placement), `kernel/kernel64/src/paging.rs` (page tables), `account.rs`, `regions.rs` and `protections.rs`. The wiring to real RAM is in `kernel/kernel64/src/mm.rs`, `memory_object.rs`, `process.rs`, `tlb.rs`, `spaces.rs`, `pressure.rs` and `reclaim.rs`, with the CPU-specific parts in `kernel/kernel64/src/arch/x86_64/mmu.rs` and `kernel/kernel64/src/arch/aarch64/mmu.rs`. The allocator shared by the kernel and every program is the `heap` crate at the top of the repository.

A note on names. TheTaaJ's journal gives each piece of work an item name such as K90 or J29, and the code comments use those names. This chapter keeps them where they help you find the code, and always says what the item was.

---

## 1. Physical memory: frames and the frame allocator

### The idea

A computer's RAM is a long row of bytes, each with a number: its **physical address**. The memory controller and the RAM chips see only these numbers. An operating system does not hand out RAM byte by byte. It cuts it into fixed-size pieces called **frames** (4 KiB on x86_64, and by default on AArch64) and hands out whole frames. A frame is the physical half of a **page**: a page is a 4 KiB piece of an address space, a frame is the 4 KiB of RAM a page may be made to point at.

Not all of the address range is RAM. The firmware hands the kernel a **memory map**: a list of ranges with a kind for each ("usable", "reserved", "ACPI tables", and so on). Ranges may overlap, and some of the usable memory is already occupied by the kernel's own image, the boot information, a ramdisk.

A **frame allocator** answers two questions: give me a free frame, and take this frame back. The simplest correct design is a **bitmap**: one bit per frame, 1 for in use, 0 for free. For 512 MiB that is 131,072 bits, 16 KiB of bitmap. It has one awkward property: the bitmap itself needs memory before there is an allocator to give it any.

### An analogy

A car park with numbered spaces and a board at the entrance with one light per space: lit means taken. To park, find an unlit light. To leave, switch yours off. The analogy stops where the board has to be built: in the car park, the board is not itself parked in one of the spaces it describes. The frame bitmap is, and so it has to choose its own place before it can describe anything.

### How TheTaaJ does it

**Addresses as types.** A physical and a virtual address are both 64-bit numbers, and mixing them up is a classic way to corrupt memory. TheTaaJ wraps each in its own type, so mixing them is a compile error:

`kernel/kernel64/src/memory/addr.rs:49-54`
```rust
macro_rules! address_type {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default)]
        #[repr(transparent)]
        pub struct $name(u64);
```

`kernel/kernel64/src/memory/addr.rs:92-93`
```rust
address_type!(PhysAddr, "An address in physical memory - what the RAM chips see.");
address_type!(VirtAddr, "An address as code sees it, translated by the page tables.");
```

Rust notes. `struct PhysAddr(u64)` is a **tuple struct** with one field: the "newtype" pattern. `#[repr(transparent)]` tells the compiler to lay it out exactly like the `u64` inside, so the safety costs nothing at run time. `#[derive(...)]` asks the compiler to write the obvious implementations of copying, comparing and hashing. `macro_rules!` defines a macro, code that writes code: one definition makes both types with all their methods.

**Everything starts in use.** The bitmap's first decision is its starting state. The comment at the top of the allocator says why:

`kernel/kernel64/src/memory/frame.rs:21-25`
```rust
//! Everything starts out "in use". The kernel then frees the ranges the
//! memory map says are usable, and re-reserves what it knows is taken
//! (itself, the ramdisk, the loader's low memory). Starting from "used"
//! means a mistake in the map can only waste memory, never hand out RAM
//! that is not really there.
```

Freeing rounds inward (a frame only partly inside a usable range is not usable) and reserving rounds outward (a frame partly used by something is not free):

`kernel/kernel64/src/memory/frame.rs:175-199`
```rust
    /// Marks every frame lying WHOLLY inside `start..end` free. Rounding
    /// inward: a frame only partly in a usable region is not usable.
    pub fn free_range(&mut self, start: PhysAddr, end: PhysAddr) {
        let first = (start.align_up(PAGE_SIZE).as_u64() / PAGE_SIZE) as usize;
        let last = ((end.align_down(PAGE_SIZE).as_u64() / PAGE_SIZE) as usize).min(self.frames);
        for index in first..last {
            if self.is_used(index) {
                self.set_free(index);
                self.free += 1;
                self.join(index);
            }
        }
    }

    /// Marks every frame touching `start..end` in use. Rounding outward:
    /// a frame partly used by something is not free.
    pub fn reserve_range(&mut self, start: PhysAddr, end: PhysAddr) {
        let first = (start.align_down(PAGE_SIZE).as_u64() / PAGE_SIZE) as usize;
        let last = ((end.align_up(PAGE_SIZE).as_u64() / PAGE_SIZE) as usize).min(self.frames);
        for index in first..last {
            if !self.is_used(index) {
                self.take(index);
            }
        }
    }
```

(`join` and `take` belong to the buddy allocator of the next section; with the first bitmap of entry 004 they were simply "set the bit".)

Freeing a frame twice is a bug in the caller, and the allocator stops the kernel at the moment of the mistake rather than hand the frame to two owners later:

`kernel/kernel64/src/memory/frame.rs:287-295`
```rust
    pub fn free(&mut self, frame: PhysAddr) {
        assert!(frame.is_aligned(PAGE_SIZE), "freeing unaligned frame {frame:?}");
        let index = (frame.as_u64() / PAGE_SIZE) as usize;
        assert!(index < self.frames, "freeing frame {frame:?} past the end of memory");
        assert!(self.is_used(index), "double free of frame {frame:?}");
        self.set_free(index);
        self.free += 1;
        self.join(index);
    }
```

**Where the bitmap goes.** Before the allocator exists, `find_free_space_avoiding` picks a spot by hand: the first place in usable memory that overlaps nothing occupied. The occupied ranges come from several lists, and there is no heap yet to join them into one, so they are passed as a function that returns a fresh iterator each time:

`kernel/kernel64/src/memory/layout.rs:38-62`
```rust
pub fn find_free_space_avoiding<U, R, I>(usable: U, reserved: R, size: u64, align: u64, limit: u64) -> Option<u64>
where
    U: IntoIterator<Item = Range<u64>>,
    R: Fn() -> I,
    I: IntoIterator<Item = Range<u64>>,
{
    for region in usable {
        let mut candidate = align_up(region.start, align);

        // Try a spot; if it hits a reservation, jump past that
        // reservation and try again. Each retry moves strictly forward,
        // so this ends.
        'retry: while candidate.checked_add(size)? <= region.end.min(limit) {
            let wanted = candidate..candidate + size;
            for taken in reserved() {
                if overlaps(&wanted, &taken) {
                    candidate = align_up(taken.end, align);
                    continue 'retry;
                }
            }
            return Some(candidate);
        }
    }
    None
}
```

Rust notes. `<U, R, I>` are **generic parameters**; the `where` clause says what they must be able to do (`R: Fn() -> I` means "R is something callable with no arguments that returns an I"). `'retry:` is a **loop label**, so `continue 'retry` jumps to the outer loop from inside the inner one. `checked_add(size)?` returns `None` instead of wrapping round on overflow, and the `?` passes that `None` straight out of the function.

**Memory in two goes** (entry 053). Before the kernel has its own page tables it can only touch the part of memory the boot tables reach: `mmu::early_reach()`, the first 4 GiB on a PC, the one GiB the kernel was loaded in on AArch64. The bitmap and every new page table must be written in that time. So `mm::init` hands memory to the allocator in two goes: what is in reach first, the tables built from it, then the rest.

`kernel/kernel64/src/mm.rs:512-516`
```rust
    // The first go: only the memory in reach.
    for range in usable().filter_map(|r| inside(&r, &reach)) {
        frames.free_range(PhysAddr::new(range.start), PhysAddr::new(range.end));
    }
    reserve_occupied(&mut frames);
```

`kernel/kernel64/src/mm.rs:561-574`
```rust
    // The second go: the tables are built, so the memory out of reach
    // can join. Then everything occupied is marked again - a region
    // that is not usable may lie over memory just freed. (Frames taken
    // for tables are not touched by either: they are in the reach,
    // which this go leaves alone, and marking a used frame used
    // changes nothing.)
    for range in usable().flat_map(|r| outside(&r, &reach)) {
        frames.free_range(PhysAddr::new(range.start), PhysAddr::new(range.end));
    }
    reserve_occupied(&mut frames);
    BOOT_FREE_FRAMES.store(frames.free_frames() as u64, Ordering::Relaxed);
    // The kernel's reserve (K85): frames programs cannot take, so that
    // the heap and page tables always find some.
    frames.set_reserve(kernel_reserve(frames.free_frames()));
```

```text
  go 1   free only  usable ∩ reach          reserve everything occupied
         - build all the page tables: every frame they take is in reach -
  go 2   free       usable - reach          reserve everything occupied, again
         - switch to the new tables -
```

`BOOT_FREE_FRAMES`, the free count at that moment, matters later: it is "the memory the machine has", used for the default memory limit of programs (section 18).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Starting state of the bitmap | Everything in use, then free what the map calls usable | Everything free, then reserve: a mistake in reading the map would hand out RAM that is not there or is occupied (entry 004) |
| Two address types | `PhysAddr` and `VirtAddr` newtypes | Plain `u64`: a physical address passed as a virtual one compiles and corrupts memory (entry 004) |
| One `mm.rs` or two | One, asking `arch::mmu` seven questions | An `mm_aarch64.rs`: the differences are about fifty lines; the other five hundred would be a copy (entry 053) |
| Memory out of early reach | Handed over in a second go | Map all memory low in the start code: it would map devices as cached memory, which a CPU may read speculatively. An assertion that table frames are in reach: detects the problem, does not solve it (entry 053) |
| Frame bitmap indexing | From physical address 0 | From the first byte of memory: worth doing (QEMU's AArch64 memory starts at 1 GiB, so 32 KiB of bitmap describe nothing), but not in the same change (entry 053) |

### See it work

On the host, the allocator's tests (`frame.rs` has tests such as `everything_starts_in_use`, `free_range_rounds_inward_reserve_rounds_outward`, `double_free_is_caught`) run with the kernel library's tests:

```
make kernel64-test
```

At every boot (TheTaaJ, `make run64` on the PC, `make run-aarch64` for AArch64), the kernel prints its count and the self-test checks the allocator on real RAM. Entry 053 quotes this AArch64 boot with 512 MiB:

```
[memory] 130737 frames free of 393216 (510 MiB), bitmap 48 KiB at 0x40000000
[selftest] frames: allocate, free, reuse; the kernel's own are not free
[selftest] top of memory: the highest free frame, at 0x5ffff000, written and read back
```

Today the frames line reads `[selftest] frames: allocate, free, a 2 MiB block and back; the kernel's own are not free` (entry 271). "Top of memory" takes the highest free frame (`allocate_highest`), writes 512 words to it and reads them back: the lowest-first allocator would otherwise never touch the top of memory, where a misread map would show. `make run-aarch64 RUN_MEMORY=6G` shows the second go (entry 053 wrote it `RUN_A64="-m 6G"`, before `run-aarch64` took `RUN_MEMORY`): entry 053 gives `[memory] 1572480 frames free of 1835008 (6142 MiB)` with five of the six GiB arriving in the second go.

### Read more

- [004 Memory: Page Tables, a Frame Allocator and a Heap](../docs/journal/004-memory-page-tables-frames-heap.md)
- [053 One Memory Manager, Two CPUs](../docs/journal/053-one-memory-manager-two-cpus.md)

---

## 2. The buddy allocator and each CPU's frames

### The idea

A bitmap answers "give me one frame" well and "give me 512 frames side by side, starting on a 2 MiB boundary" badly: it has to scan for a run of free bits, and after a while of mixed use there may be none. Contiguous memory is needed for **big pages** (section 4) and for **DMA**, where a device reads and writes memory by physical address and needs one unbroken range.

The **buddy allocator** solves this. Memory is kept as blocks of 1, 2, 4, 8 ... frames, each block aligned to its own size. The power of two is the block's **order**: order 0 is one frame, order 9 is 512 frames (2 MiB). Two blocks of order *k* that together make an aligned block of order *k+1* are **buddies**. To allocate order *k*, take a free block of order *k*; if there is none, split a bigger one in halves, again and again. To free, put the block back, and if its buddy is free too, join them into one block of the next order, again and again. Finding a block's buddy is one XOR: block number `i` at order `k` has buddy `i ^ 1`.

```text
 order 2:  [ 0  1  2  3 ]                 one free block of 4 frames
 ask for order 0:
 order 1:  [ 0  1 ][ 2  3 ]               split: keep [0 1], [2 3] free at order 1
 order 0:  [0][1]                         split: keep [0] (given out), [1] free at order 0
 free frame 0: buddy of 0 at order 0 is 1 (0 ^ 1), free -> join to [0 1]
               buddy of [0 1] at order 1 is [2 3], free -> join to [0 1 2 3]
```

The second problem is **contention**. With one lock around the allocator, every CPU that needs a frame waits for every other. A common fix is a small **per-CPU cache**: each CPU keeps a few free frames of its own and takes the shared lock only to refill a batch at a time.

### An analogy

A baker sells bread in whole loaves, halves and quarters. Asked for a quarter with only whole loaves left, she cuts a loaf in half and one half in half again, and keeps the two pieces she did not sell. When two neighbouring quarters come back unsold, she can sell them again as a half. The analogy stops at the knife: bread cannot be glued back together, frames can. And the per-CPU cache is each shop assistant keeping a few quarters under the counter so they do not queue at the bread board for every sale.

### How TheTaaJ does it

The allocator keeps a bitmap per order instead of linked lists, beside the per-frame bitmap it always had:

`kernel/kernel64/src/memory/frame.rs:51-64`
```rust
pub struct FrameAllocator {
    /// The frames' bits (1 = in use), then each order's heads.
    bits: &'static mut [u64],
    /// Where each order's bitmap starts in `bits`.
    starts: [usize; ORDERS],
    frames: usize,
    free: usize,
    /// Free blocks of each order.
    counts: [usize; ORDERS],
    /// For each order, no word below this one has a set bit.
    hints: [usize; ORDERS],
    /// Frames only the kernel may take (K85).
    reserve: usize,
}
```

Rust notes. `&'static mut [u64]` is a **mutable reference to a slice** that lives for the whole run (`'static` is a **lifetime**: how long a reference is valid). The bitmap is memory the kernel found by hand, not something the allocator owns, so the allocator borrows it for ever.

A bit at order `k` is set when that block is free and whole (a "head", not part of a bigger free block). Allocation takes the lowest head of the smallest order that has one, and splits:

`kernel/kernel64/src/memory/frame.rs:204-221`
```rust
    pub fn allocate_block(&mut self, order: usize) -> Option<PhysAddr> {
        if order > MAX_ORDER {
            return None;
        }
        let (mut from, mut block) = (order..ORDERS).find_map(|from| Some((from, self.lowest_head(from)?)))?;
        self.remove_head(from, block);
        while from > order {
            from -= 1;
            block <<= 1;
            self.add_head(from, block + 1);
        }
        let first = block << order;
        for index in first..first + (1 << order) {
            self.set_used(index);
        }
        self.free -= 1 << order;
        Some(PhysAddr::new(first as u64 * PAGE_SIZE))
    }
```

Each split keeps the lower half (`block <<= 1`) and leaves the upper half (`block + 1`) free one order down. Freeing goes the other way:

`kernel/kernel64/src/memory/frame.rs:143-153`
```rust
    /// Gives frame `index`, just marked free, to the blocks: it joins its
    /// buddy, and that pair its buddy, while they are free.
    fn join(&mut self, index: usize) {
        let (mut order, mut block) = (0, index);
        while order < MAX_ORDER && self.is_head(order, block ^ 1) {
            self.remove_head(order, block ^ 1);
            block >>= 1;
            order += 1;
        }
        self.add_head(order, block);
    }
```

The biggest block is order 10, 4 MiB (`MAX_ORDER`), one order above a 2 MiB big page. A contiguous run for DMA comes from the smallest block that holds it, and its unused tail is given back (`allocate_contiguous`). Lowest block first means low memory is used first and big blocks stay whole as long as they can.

**Page size per build.** On AArch64 the kernel can also be built with 16 or 64 KiB pages (K205). `PAGE_SIZE` is a constant per build, and the big-page order follows from it:

`kernel/kernel64/src/memory/addr.rs:30-37`
```rust
/// A big page (K90, K91): what one entry of the table above the last
/// maps - a table is one page of 8-byte entries, so `PAGE_SIZE / 8`
/// pages. 2 MiB with 4 KiB pages (x86_64, and AArch64's default);
/// 32 MiB with 16 KiB, 512 MiB with 64 KiB (K205). `BIG_PAGE_ORDER` is
/// its size in the frame allocator's orders: 9, 11 or 13.
pub const BIG_PAGE_ORDER: u32 = PAGE_SIZE.trailing_zeros() - 3;
pub const BIG_PAGE_FRAMES: u64 = 1 << BIG_PAGE_ORDER;
pub const BIG_PAGE_SIZE: u64 = PAGE_SIZE * BIG_PAGE_FRAMES;
```

This chapter speaks of 4 KiB pages and 2 MiB big pages, the default everywhere.

**Each CPU's frames** (K69, entry 271). A page fault in a program takes a frame from its own CPU's store of up to 16, and refills 16 at a time under one take of the allocator's lock:

`kernel/kernel64/src/mm.rs:152-174`
```rust
/// A frame for a program's page (K69), not zeroed: from this CPU's own,
/// filled from the allocator when they run out. None rather than a
/// frame of the kernel's reserve (K85).
pub fn program_frame() -> Option<PhysAddr> {
    let mut cache = CPU_CACHES[mmu_cpu()].lock();
    if cache.count == 0 {
        with_frames(|frames| {
            while cache.count < CPU_FRAMES {
                let Some(frame) = frames.allocate_for_program() else { break };
                let at = cache.count;
                cache.frames[at] = frame.as_u64();
                cache.count += 1;
            }
        });
        CACHED.fetch_add(cache.count, Ordering::Relaxed);
    }
    if cache.count == 0 {
        return None;
    }
    cache.count -= 1;
    CACHED.fetch_sub(1, Ordering::Relaxed);
    Some(PhysAddr::new(cache.frames[cache.count]))
}
```

Rust notes. `CPU_CACHES[cpu].lock()` returns a **lock guard**: a value that holds the lock while it exists and releases it when it goes out of scope (its `Drop` runs). `IrqLock` is the kernel's spin lock that also turns interrupts off while held, so an interrupt handler on the same CPU can never find it held by the code it interrupted. `with_frames(|frames| ...)` takes a **closure** (an inline function, `|args| body`) and runs it with the global allocator locked. `let Some(frame) = ... else { break };` is **let-else**: if the pattern does not match, run the `else` block, which must leave the scope.

The frames in the CPUs' caches are counted as free (`CACHED`) by the memory report, the reserve check and the pressure signal. A fault also zeroes its page outside every lock (section 9).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The free lists | A bitmap per order, with a count and a hint | Linked lists through the free frames: they write into free memory (much of it unreachable at boot), and a lookup by address ("is my buddy free?") needs the bitmap anyway (entry 271) |
| Largest block | 4 MiB (order 10) | Bigger: nothing asks for more than 2 MiB yet, and a bigger top order splits more often (entry 271) |
| What each CPU caches | Frames for programs' pages, 16 a CPU | Also the kernel heap's own per-CPU caches: not on the fault path; done later as K200 (section 5) |

### See it work

`make kernel64-test` on the host runs the allocator's tests: `freed_blocks_join_their_buddies`, `blocks_are_aligned_to_their_size`, `reserving_inside_a_block_keeps_the_rest_free`, `contiguous_runs`. Entry 271 reports 273 kernel library tests passing at the time.

Entry 271 measured it with `make bigmem64-test` (TheTaaJ under QEMU with KVM, 4 CPUs, 4 GiB): the buddy allocator alone cost nothing measurable ("it is for big blocks, not for speed"), and the per-CPU store showed no clear gain on 4 emulated CPUs, where a fault's time is mostly the exit to the host and zeroing the page. The gain came with big pages, section 4.

### Read more

- [271 A buddy allocator, each CPU's own frames, and 2 MiB pages](../docs/journal/271-memory-3.md)

---

## 3. Virtual memory and page tables

### The idea

Programs do not use physical addresses. Every address a program (or the kernel) uses is a **virtual address**, and the CPU's **MMU** (memory management unit) translates it to a physical one on every access. The translation is described by **page tables**: a tree in memory that the CPU walks by itself. This gives three things at once:

- **isolation**: each process has its own tree, so the same virtual address in two processes leads to different frames, and a process cannot even name another's memory;
- **permissions**: each entry says whether the page may be written, run, or touched from user mode;
- **flexibility**: a virtual page can point at any frame, or at nothing, and the kernel can change that later.

On x86_64 (and AArch64 with 4 KiB pages) a 48-bit virtual address is split into four 9-bit indices and a 12-bit offset. Each table is one 4 KiB page of 512 entries of 8 bytes:

```text
 63      48 47    39 38    30 29    21 20    12 11         0
 +---------+--------+--------+--------+--------+------------+
 |  sign   | PML4   | PDPT   |  PD    |  PT    |  offset    |
 +---------+--------+--------+--------+--------+------------+
             |        |        |        |
   CR3 ----> PML4[i] -> PDPT[j] -> PD[k] -> PT[l] -> frame + offset
                         (1 GiB    (2 MiB
                          page)     page)
```

**CR3** (on AArch64, **TTBR0** and **TTBR1**) holds the physical address of the top table. Each entry holds the physical address of the next table, or, at the last level, of the frame, plus flag bits. An entry at the PD level can instead map a whole 2 MiB page directly (a **huge** or **big** page; section 4). Bits 63-48 must copy bit 47: addresses are "canonical", which splits the space into a **lower half** (programs) and an **upper half** (the kernel).

The walk costs up to four memory reads per access, so the CPU caches finished translations in the **TLB** (translation lookaside buffer; section 11).

There is a catch for the kernel: the tables contain physical addresses, but the kernel itself can only use virtual ones. To edit a table it must reach that table's frame through some mapping. The usual answer is a **direct map**: all of physical memory mapped at one fixed virtual offset, so physical `p` is at virtual `offset + p`.

### An analogy

A large office building's mail room. A letter addressed "Floor 3, Wing B, Room 12" is routed by a chain of directories: the building directory says where floor 3's directory is, that one says where wing B's list is, and so on. Each tenant (process) has its own building directory, so "Floor 3, Wing B, Room 12" leads to different desks for different tenants. A runner who memorises recent routes (the TLB) skips the directories. The analogy stops at permissions: a mail room does not refuse to deliver to a room because the room is "read-only".

### How TheTaaJ does it

**The kernel's address space.** Entry 004 fixed the layout, and entry 053 kept the same numbers on AArch64 (both translate 48 bits):

`kernel/kernel64/src/mm.rs:13-25`
```rust
//! ```text
//!        0x0000_0000_0000_0000  lower half: nothing (for user space).
//!                               Address 0 faults, so null pointers do.
//!        0xFFFF_8000_0000_0000  the direct map: all physical memory,
//!                               read/write, never executable
//!        0xFFFF_C000_0000_0000  the kernel heap, growing upward
//!        0xFFFF_D800_0000_0000  kernel thread stacks, each with a guard
//!        0xFFFF_E000_0000_0000  device registers (MMIO), uncached
//!        0xFFFF_FFFF_8000_0000  the kernel image: code read+execute,
//!                               rodata read-only, data read/write -
//!                               and an unmapped guard page below the
//!                               boot stack
//! ```
```

Reaching a frame through the direct map is one addition:

`kernel/kernel64/src/memory/addr.rs:116-123`
```rust
pub fn physical_offset() -> u64 {
    PHYSICAL_OFFSET.load(Ordering::Acquire)
}

/// The virtual address at which the kernel can reach physical `address`.
pub fn phys_to_virt(address: PhysAddr) -> VirtAddr {
    VirtAddr::new(address.as_u64().wrapping_add(physical_offset()))
}
```

The offset is 0 while the boot tables map memory at its own address, and `DIRECT_MAP` after the switch. The direct map is built with 2 MiB pages wherever they fit (`map_direct`, `mm.rs:241-276`).

**The kernel's own terms for flags.** Callers never see a CPU's bits. They ask in `Flags`, whose numbers happen to be x86_64's:

`kernel/kernel64/src/paging.rs:58-87`
```rust
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Flags(u64);

impl Flags {
    pub const NONE: Flags = Flags(0);
    /// The entry is valid. Without it the CPU ignores every other bit.
    pub const PRESENT: Flags = Flags(1 << 0);
    /// Writes allowed. In ring 0 this is only enforced with CR0.WP set.
    pub const WRITABLE: Flags = Flags(1 << 1);
    /// Ring 3 may use it. Must be set at every level of the walk.
    pub const USER: Flags = Flags(1 << 2);
    /// PWT: writes go straight to memory instead of staying in the cache.
    pub const WRITE_THROUGH: Flags = Flags(1 << 3);
    /// PCD: no caching at all. With WRITE_THROUGH, the default PAT makes
    /// this "uncacheable" - what device registers need: every read must
    /// reach the device, and every write must leave the CPU, in order.
    pub const NO_CACHE: Flags = Flags(1 << 4);
    /// In a PDPT or PD entry: this is the page itself, not a table.
    pub const HUGE: Flags = Flags(1 << 7);
    /// Survives a CR3 reload in the TLB: for kernel mappings, which every
    /// address space shares. Needs CR4.PGE.
    pub const GLOBAL: Flags = Flags(1 << 8);
    /// Instruction fetches fault. Needs EFER.NXE - without it this bit is
    /// reserved and setting it faults on every access.
    pub const NO_EXECUTE: Flags = Flags(1 << 63);
    /// Ignored by the CPU (bits 9-11 are the OS's to use). Marks a leaf
    /// whose frame belongs to the address space: tearing the space down
    /// frees it. A mapping of someone else's memory - a device, shared
    /// memory - is left without it, and its frame survives.
    pub const OWNED: Flags = Flags(1 << 9);
```

`OWNED` is the one TheTaaJ invented, in a bit the CPU ignores. It answers "when this address space is torn down, is this frame mine to free?" Much of the rest of the chapter turns on it: shared pages, the zero page and sealed file pages are all mapped *without* it.

A `Format` turns `Flags` into each CPU's entry. On AArch64 several bits have the opposite sense (a READ_ONLY bit instead of a WRITABLE one), and execute permission is split between the kernel and user mode:

`kernel/kernel64/src/paging.rs:482-491`
```rust
                // Execution is allowed to at most one side: a page the
                // kernel may run is never runnable by programs, and the
                // kernel never runs a program's page.
                entry |= if flags.contains(Flags::NO_EXECUTE) {
                    a64::NO_KERNEL_EXECUTE | a64::NO_USER_EXECUTE
                } else if user {
                    a64::NO_KERNEL_EXECUTE
                } else {
                    a64::NO_USER_EXECUTE
                };
```

The same `Format` also knows the shape of the tree: four levels, five with x86's LA57 (57-bit addresses, which the kernel follows when the loader switched it on), and the RISC-V shapes for a later port.

**The walk.** `translate` walks the tables the way the CPU would. It is used by the kernel and by every host test:

`kernel/kernel64/src/paging.rs:1077-1106`
```rust
    /// Walks the tables the way the CPU would.
    pub fn translate(&self, virt: VirtAddr) -> Option<Translation> {
        let top = self.format.levels();
        let mut table = self.table(self.root);
        for level in (1..=top).rev() {
            let entry = table[self.index(virt, level)];
            if !self.format.is_present(entry) {
                return None;
            }
            // The root cannot hold a page itself: not a tree the CPU
            // would walk.
            if level == top && !self.format.is_table(entry) {
                return None;
            }
            let leaf = level == 1 || !self.format.is_table(entry);
            if leaf {
                // In a big page's entry the low address bits are not
                // address (x86 keeps a flag there), so they are cut off.
                let page_size = self.format.covers(level);
                let within = virt.as_u64() & (page_size - 1);
                return Some(Translation {
                    physical: PhysAddr::new((self.format.address(entry) & !(page_size - 1)) + within),
                    flags: self.format.flags(entry, level > 1),
                    page_size,
                });
            }
            table = self.table(PhysAddr::new(self.format.address(entry)));
        }
        unreachable!("level 1 is always a leaf")
    }
```

Level numbering in the code: level 1 is always the last (4 KiB pages), level 2 the one with 2 MiB pages, the root is `levels()`. `self.table(frame)` turns a physical table address into a slice through the offset, inside an `unsafe` block:

`kernel/kernel64/src/paging.rs:867-875`
```rust
    /// The table at physical address `frame`.
    #[allow(clippy::mut_from_ref)] // the tables live outside `self`
    fn table(&self, frame: PhysAddr) -> &mut Table {
        // SAFETY: the contract of `new`/`set_offset` makes this a valid
        // address of a page table of the format's entries, aligned to a
        // page. The returned reference is only ever used within one
        // method call, with no other reference to the same table alive.
        unsafe { core::slice::from_raw_parts_mut(frame.as_u64().wrapping_add(self.offset) as *mut u64, self.format.entries()) }
    }
```

Rust notes. **`unsafe`** marks code whose correctness the compiler cannot check, here turning a number into a slice of memory. It does not switch checks off elsewhere; it marks the places where a human made a promise. TheTaaJ writes each promise in a `// SAFETY:` comment, and a function that needs its caller to promise something is itself `unsafe fn`, with a `# Safety` section.

**Mapping.** `map` walks down, creating missing tables as it goes, and refuses to overwrite:

`kernel/kernel64/src/paging.rs:912-952`
```rust
    pub fn map(
        &mut self,
        virt: VirtAddr,
        phys: PhysAddr,
        size: PageSize,
        flags: Flags,
        frames: &mut impl FrameSource,
    ) -> Result<(), MapError> {
        if !virt.is_aligned(size.bytes()) || !phys.is_aligned(size.bytes()) {
            return Err(MapError::Misaligned);
        }
        let user = flags.contains(Flags::USER);
        // The level the page's entry is at.
        let target = match size {
            PageSize::Size2M => 2,
            PageSize::Size4K => 1,
        };

        let top = self.format.levels();
        let root = self.table(self.root);
        let i = self.index(virt, top);
        let mut next = self.next_table(root, i, user, frames)?;
        // The root for user mode sees the same lower half (K94).
        if let Some(shadow) = self.shadow {
            if i < self.format.kernel_slots().start {
                self.table(shadow)[i] = root[i];
            }
        }
        // Down to the table that holds the page's entry.
        for level in (target + 1..top).rev() {
            let table = self.table(next);
            next = self.next_table(table, self.index(virt, level), user, frames)?;
        }
        let leaf = self.table(next);
        let i = self.index(virt, target);
        if self.format.is_present(leaf[i]) {
            return Err(MapError::AlreadyMapped);
        }
        leaf[i] = self.format.leaf_entry(phys, size, flags);
        Ok(())
    }
```

Rust notes. `Result<(), MapError>` is either `Ok(())` (success, nothing to return) or `Err(error)`. `&mut impl FrameSource` means "a mutable reference to any type that implements the `FrameSource` **trait**". A trait is a set of methods a type promises to have; here two, `allocate_frame` and `free_frame`. The real allocator implements it, and so does a host test's fake memory, which is how the page-table code runs on the development machine with a `Vec` standing in for RAM.

`map` does not flush the TLB: on x86 the CPU never caches "not present", so a new mapping needs no flush. Removing one does (section 11). On AArch64 a new mapping may not be seen at once; `mmu::commit_mappings()` (`dsb ishst; isb`) is called after each batch (entry 053).

**One kernel half, shared.** Every process's tree has the same upper half: `new_user` copies the kernel's top-level entries once, and `fill_kernel_slots` makes sure the kernel never adds a new top-level entry later, so the copies never go stale. On AArch64 there is nothing to copy: TTBR1 holds the kernel's tree, TTBR0 the process's.

`kernel/kernel64/src/paging.rs:759-776`
```rust
    pub unsafe fn new_user(
        frames: &mut impl FrameSource,
        offset: u64,
        kernel: &PageTables,
    ) -> Option<PageTables> {
        // SAFETY: the caller's promise, passed on.
        let tables = unsafe { PageTables::new_in(frames, offset, kernel.format) }?;
        // On AArch64 there is nothing to share: the CPU has a second
        // root register for the upper half, and the kernel's tree
        // stays in it while this one comes and goes in the first.
        if kernel.format.shares_kernel_root() {
            let slots = kernel.format.kernel_slots();
            let source = kernel.table(kernel.root);
            let target = tables.table(tables.root);
            target[slots.clone()].copy_from_slice(&source[slots]);
        }
        Some(tables)
    }
```

Tearing down frees every table of the lower half and every `OWNED` frame below it, and nothing else:

`kernel/kernel64/src/paging.rs:830-851`
```rust
    fn free_table(&self, frame: PhysAddr, level: u32, frames: &mut impl FrameSource) {
        let table = self.table(frame);
        for &entry in table.iter() {
            if !self.format.is_present(entry) {
                continue;
            }
            let leaf = level == 1 || !self.format.is_table(entry);
            if !leaf {
                self.free_table(PhysAddr::new(self.format.address(entry)), level - 1, frames);
            } else if self.format.flags(entry, level > 1).contains(Flags::OWNED) {
                // A 4 KiB frame, or a 2 MiB page's 512 (K91).
                let (first, count) = match level {
                    2 => (self.format.address(entry) & !(BIG - 1), BIG / PAGE_SIZE),
                    _ => (self.format.address(entry), 1),
                };
                for n in 0..count {
                    frames.free_frame(PhysAddr::new(first + n * PAGE_SIZE));
                }
            }
        }
        frames.free_frame(frame);
    }
```

**The kernel's own permissions.** The kernel maps itself with the tightest permissions each part allows: code read and execute, constants read only, data read and write but never execute. On the PC, `enable_protection` makes those bits real: EFER.NXE gives the no-execute bit meaning, and CR0.WP makes read-only pages read-only for the kernel too.

`kernel/kernel64/src/arch/x86_64/mmu.rs:97-110`
```rust
pub unsafe fn enable_protection(no_execute: bool) {
    if no_execute {
        write_msr(EFER, read_msr(EFER) | EFER_NXE);
    }
    let mut cr0: u64;
    asm!("mov {}, cr0", out(reg) cr0, options(nomem, nostack, preserves_flags));
    cr0 |= CR0_WP;
    asm!("mov cr0, {}", in(reg) cr0, options(nostack, preserves_flags));

    let mut cr4: u64;
    asm!("mov {}, cr4", out(reg) cr4, options(nomem, nostack, preserves_flags));
    cr4 |= CR4_PGE;
    asm!("mov cr4, {}", in(reg) cr4, options(nostack, preserves_flags));
}
```

No page is ever both writable and executable ("W^X"). The boot stack has an unmapped guard page below it, so an overflow faults at once and the handler can name it.

**Changing tables under running code on AArch64** (entry 053). On x86, `mov cr3` switches tables in one instruction. AArch64 has a rule called **break before make**: an address must not go straight from one valid translation to a different valid one, because if the TLB held both (an old 2 MiB entry and a new 4 KiB one) the result is undefined. So there must be a moment with no kernel translation at all, during which the TLB is emptied. The kernel's own code would have no translation either. The way out was the low mapping of the start code, which still maps the kernel at its physical address: the kernel calls a small routine *at its physical address*, which turns the kernel's half off, empties the TLB, loads the new root and turns the half back on:

`kernel/kernel64/src/arch/aarch64/mmu.rs:180-190`
```text
    mrs     x9, tcr_el1
    orr     x10, x9, #(1 << 23)     // EPD1: look nothing up through TTBR1
    msr     tcr_el1, x10
    isb                             // the kernel's half no longer exists
    tlbi    vmalle1                 // forget every translation remembered
    dsb     nsh                     // ...and wait until that is done
    isb
    msr     ttbr1_el1, x0           // the new tables
    msr     tcr_el1, x9             // the kernel's half exists again
    isb
    ret                             // to a high address: the new tables' first use
```

`kernel/kernel64/src/arch/aarch64/mmu.rs:206-219`
```rust
pub unsafe fn install_kernel_tables(root: u64, _no_execute: bool) {
    // The routine's low address: where its bytes really are.
    let low = kernel_physical(replace_kernel_tables as *const () as u64);
    assert!(early_reach().contains(&low), "the kernel image runs over the end of the one GiB mapped low");
    // SAFETY: `low` is the routine's own code, seen through the low
    // mapping, which is executable; it takes one number and follows
    // the C convention as far as it uses anything (x0, x9, x10, x30).
    let replace: extern "C" fn(u64) = unsafe { core::mem::transmute(low as *const ()) };
    replace(root);

    // The low mapping has done its last job.
    // SAFETY: the caller promised nothing uses a low address.
    unsafe { low_half_off() };
}
```

Rust notes. `core::mem::transmute` reinterprets the bits of one type as another, here a number as "a function taking one `u64`". Entry 053 calls it "the most dangerous function in Rust" and this "one of its few honest uses".

Afterwards the low half is off, and address 0 faults on AArch64 as it does on the PC.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Reaching tables | A direct map of all physical memory | Recursive mapping or temporary mappings: (inferred) the direct map makes any frame one addition away, which the rest of the kernel uses constantly |
| Page tables as pure logic | `paging.rs` never loads CR3 or flushes; tested on the host with fake memory | Code that touches the CPU directly: a wrong decision becomes a hang instead of an assertion with a line number (entry 004) |
| Kernel permissions | Code RX, rodata R, data RW+NX, guard page under the stack | Everything RWX as the boot tables had it: a stray write into code becomes silent corruption (entry 004) |
| The AArch64 table change | Through the low mapping, kernel half off in between | Just write TTBR1 and flush: works in QEMU, which does not model TLB conflicts, breaks the rule on real CPUs (entry 053) |
| Turning the kernel half off | `TCR.EPD1`, one bit | Point TTBR1 at an empty table: needs a zeroed page at a known physical address (entry 053) |
| The low half afterwards | Off | Left on: a null pointer plus an offset would read kernel memory instead of faulting (entry 053) |
| Lock order | HEAP, then TABLES, then FRAMES, whenever more than one is held | No fixed order: deadlock between them becomes possible (entry 004) |

### See it work

Host: `make kernel64-test` runs, among others, `maps_and_translates_a_4k_page`, `refuses_to_map_twice_or_misaligned_or_inside_a_huge_page`, `processes_share_the_kernel_half_and_give_everything_back`, and the AArch64 entry tests checked against the manual's bits.

TheTaaJ, every boot (`make run64`): the self-test lines that `check-boot.sh` requires at least the last of:

```
[selftest] paging: map, alias through the direct map, unmap
[selftest] protections: code RX, rodata R, data RW+NX, null and stack guard unmapped
[selftest] memory: all passed
```

`make fault64-test` builds one kernel per deliberate fault (an unmapped read, a write to read-only data, executing data, a stack overflow) and boots each; every fault must be caught and named. On AArch64 the kernel also asks the CPU itself (`at` instructions) about its real tables; entry 053 quotes `[paging] the low half is off: address 0 and 0x40080d9c, where this code really is, translate to nothing`.

### Read more

- [004 Memory: Page Tables, a Frame Allocator and a Heap](../docs/journal/004-memory-page-tables-frames-heap.md)
- [053 One Memory Manager, Two CPUs](../docs/journal/053-one-memory-manager-two-cpus.md)

---

## 4. Big pages: 2 MiB at a time

### The idea

A 4 KiB page means one TLB entry, one page fault and one page-table entry per 4 KiB. A program touching 1 GiB takes 262,144 faults and wants 262,144 TLB entries, far more than any TLB holds. A **big page** (x86 calls it a huge page, AArch64 a block) is a PD-level entry that maps 2 MiB directly: one entry, one fault, one TLB slot for 512 pages. The cost: it needs 512 physically contiguous, 2 MiB-aligned frames (which the buddy allocator provides), and if part of it must change (one page made read-only, one page given back) it must first be **split** into 512 small entries.

### An analogy

Renting a whole floor of an office building on one lease instead of 512 single-room leases. One signature, one key. If later one room must be locked away from you, the floor lease has to be rewritten as 512 room leases first. The analogy stops at the key: one floor key is one TLB entry, and the TLB is the size of a key ring, which is exactly why fewer keys matter.

### How TheTaaJ does it

**For programs' reserved memory** (K91, entry 271). When a program first writes a page of reserved memory (section 9), the fault tries to fill the whole 2 MiB window with one big page:

`kernel/kernel64/src/process.rs:986-1013`
```rust
fn fill_big(process: &Process, mappings: &Regions<Mapping>, tables: &mut PageTables, address: u64, access: Access, flags: Flags) -> bool {
    let window = address & !(BIG - 1);
    let Some((range, Mapping::Reserved(protections))) = mappings.find(address) else { return false };
    if window < range.start || window + BIG > range.end || protections.uniform(window..window + BIG) != Some(access) {
        return false;
    }
    if !tables.window_is_empty(VirtAddr::new(window)) || !process.account.charge(BIG / PAGE_SIZE) {
        return false;
    }
    let block = mm::with_frames(|frames| {
        if frames.program_can_take(BIG_PAGE_FRAMES) { frames.allocate_block(BIG_PAGE_ORDER) } else { None }
    });
    let Some(block) = block else {
        process.account.uncharge(BIG / PAGE_SIZE);
        return false;
    };
    // SAFETY: a fresh block, through the direct map. Zeroed, as every
    // page a program is given.
    unsafe { phys_to_virt(block).as_mut_ptr::<u8>().write_bytes(0, BIG as usize) };
    if tables.map(VirtAddr::new(window), block, PageSize::Size2M, flags, &mut mm::LockedFrames).is_err() {
        mm::with_frames(|frames| frames.free_block(block, BIG_PAGE_ORDER));
        process.account.uncharge(BIG / PAGE_SIZE);
        return false;
    }
    mmu::commit_mappings();
    BIG_PAGES.fetch_add(1, Ordering::Relaxed);
    true
}
```

Four conditions, each a `return false`: the window lies wholly inside one reservation, it has one access throughout, nothing in it is mapped yet, and the program's limit and the machine allow 512 pages more. Otherwise the fault falls back to one 4 KiB page.

**Splitting.** `munmap`, `madvise(MADV_DONTNEED)` and `mprotect` on part of a big page split it first: a new last-level table of 512 entries with the same frames and flags is written and swapped in. Every address translates as before, so no flush is needed:

`kernel/kernel64/src/paging.rs:1000-1020`
```rust
    /// Splits the 2 MiB page `virt` is in, if it is one, into 512 pages
    /// of 4 KiB: the same frames, the same flags (K91). True if it was.
    /// The caller need not flush: every address translates as before.
    pub fn split(&mut self, virt: VirtAddr, frames: &mut impl FrameSource) -> Result<bool, MapError> {
        let format = self.format;
        let Some((table, i)) = self.window(virt) else { return Ok(false) };
        let entry = table[i];
        if !format.is_present(entry) || format.is_table(entry) {
            return Ok(false);
        }
        let flags = format.flags(entry, true).without(Flags::HUGE);
        let first = format.address(entry) & !(BIG - 1);
        let frame = frames.allocate_frame().ok_or(MapError::OutOfFrames)?;
        let small = self.table(frame);
        for (n, slot) in small.iter_mut().enumerate() {
            *slot = format.leaf_entry(PhysAddr::new(first + n as u64 * PAGE_SIZE), PageSize::Size4K, flags);
        }
        let (table, i) = self.window(virt).expect("found above");
        table[i] = format.table_entry(frame, flags.contains(Flags::USER));
        Ok(true)
    }
```

Each of the 512 small pages keeps the `OWNED` flag, so tearing down still frees every frame once.

**For memory objects** (K93, entry 272). A memory object (section 6) of 2 MiB or more is made from buddy blocks 512 frames at a time, and mapped on a 2 MiB boundary. Where a run of 512 side-by-side frames lands on a boundary, it becomes one big page:

`kernel/kernel64/src/process.rs:775-793`
```rust
            // 512 frames side by side, on a 2 MiB boundary: one big page
            // (K93), so a 3 GiB object is 1536 entries, not 786432.
            let run = &all[n..all.len().min(n + BIG_PAGE_FRAMES)];
            // Plain memory only: a device's keeps its cache flags in
            // pages of 4 KiB, as ever. And only where nothing is left
            // in the window: an earlier mapping of 4 KiB pages there
            // leaves its (empty) table behind, and the window's entry
            // then is that table - the pages go into it instead.
            let big = plain
                && run.len() == BIG_PAGE_FRAMES
                && page.is_aligned(BIG)
                && run[0].is_aligned(BIG)
                && run.iter().enumerate().all(|(i, f)| f.as_u64() == run[0].as_u64() + i as u64 * PAGE_SIZE)
                && tables.window_is_empty(page);
            let size = if big { PageSize::Size2M } else { PageSize::Size4K };
            if tables.map(page, run[0], size, flags, frames).is_err() {
                return Err(n); // out of frames for page tables
            }
            n += if big { BIG_PAGE_FRAMES } else { 1 };
```

Rust notes. `run.iter().enumerate().all(|(i, f)| ...)` is an **iterator chain**: walk the slice, pair each item with its index, and ask whether the closure holds for all of them. `&all[a..b]` is a **sub-slice**, a view of part of a slice without copying.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| When a big page | On the first fault in an empty 2 MiB window of a reservation, all one access | `MAP_HUGETLB` on request: programs would have to ask, and almost none would. Promoting 512 small pages later, as Linux's khugepaged does: a scanner, for memory mostly filled at once anyway (entry 271) |
| Part of a big page changed | Split it into 512 small pages | Refuse the change: `mprotect` on one page of a heap must work (entry 271) |
| Big pages for objects | Plain memory, where frames run side by side | Every object: device registers and DMA memory are mapped with their own caching (entry 272) |

### See it work

Host: `big_pages_split_and_go_x86` and `big_pages_split_and_go_aarch64` in `paging.rs`, part of `make kernel64-test`. That test caught a double free (a 4 KiB page's frame rounded down to 2 MiB) before any boot did (entry 271).

TheTaaJ: `make bigmem64-test` (and `make aarch64-bigmem-test`) boots with 4 GB and 4 CPUs and types `bigmem faults`: 4 threads touch 256 MiB each at once. Entry 271's measurement: about 1100-1300 faults a millisecond before big pages, 2293 and 2568 (in 4 KiB pages' worth) after, "one fault, and one zeroing of 2 MiB, does what 512 did". The same test runs `bigobj`, a 1.5 GiB object mapped on 2 MiB boundaries; entry 272 quotes `bigobj: 1536 MiB made in 134 ms, mapped in 627 us, on 2 MiB boundaries` on the PC with KVM, and the test requires `bigobj: all passed`. `with programs pages` (in `make pages64-test`) checks that an `mprotect` of one page inside a big page leaves its neighbours writable.

### Read more

- [271 A buddy allocator, each CPU's own frames, and 2 MiB pages](../docs/journal/271-memory-3.md)
- [272 Memory objects up to 4 GiB, and a program's data copied only when written](../docs/journal/272-memory-4.md)

---

## 5. The kernel heap, and each CPU's small blocks

### The idea

Frames are 4 KiB. Most kernel data structures are a few dozen bytes: a message buffer, a handle-table entry, a thread record. A **heap** cuts bigger regions into blocks of any size and takes them back. In Rust, the types `Box`, `Vec` and `String` need exactly one thing from the environment: a type that implements the `GlobalAlloc` trait, registered with `#[global_allocator]`.

A classic simple heap is a **free list**: free memory is a list of blocks, each storing its own size and a pointer to the next one *inside the free memory itself*, so the list costs nothing. **First fit** takes the first block big enough. Freeing puts the block back in address order and **coalesces** it with neighbours that touch; without that, the heap decays into small blocks no larger request fits (**fragmentation**). It is O(n) in the number of free blocks.

Fast allocators add **size classes**: small requests are rounded up to one of a few sizes, and each size keeps its own stack of free blocks, often per CPU ("magazines"), so the common case takes no shared lock.

### An analogy

A roll of fabric in a shop. A customer asks for 30 cm; the clerk measures from the first piece long enough and cuts. Returned offcuts are laid back in order, and two offcuts that were next to each other are taped back into one. Size classes are the pre-cut squares in a bin by the till for the most common sizes. The analogy stops at the tape: fabric does not join seamlessly, freed memory does.

### How TheTaaJ does it

The allocator is its own crate, `heap`, shared by the kernel and every program (section 8). It does not know where its memory comes from; it is handed regions:

`heap/src/lib.rs:131-180`
```rust
    /// Memory for `layout`, or None if no free block fits.
    pub fn allocate(&mut self, layout: Layout) -> Option<*mut u8> {
        let size = block_size(&layout);
        let align = layout.align().max(UNIT);

        // `link` is the pointer that points at `block`: the head, or the
        // previous block's `next`. Rewriting it is how a block leaves the
        // list.
        let mut link: *mut *mut FreeBlock = &mut self.head;
        // SAFETY: `link` always points at a live list pointer, and every
        // block in the list is a valid FreeBlock inside memory the heap
        // owns, as add_region and deallocate promise.
        unsafe {
            while !(*link).is_null() {
                let block = *link;
                let block_start = block as usize;
                let block_end = block_start + (*block).size;

                let start = round_up(block_start, align);
                let end = start + size;
                if end > block_end {
                    link = &mut (*block).next;
                    continue;
                }

                // Fits. Up to two leftovers, each 0 or >= UNIT bytes:
                //   front: block_start..start (alignment padding)
                //   tail:  end..block_end
                let next = (*block).next;
                let tail = block_end - end;
                let after = if tail > 0 {
                    let rest = end as *mut FreeBlock;
                    rest.write(FreeBlock { size: tail, next });
                    rest
                } else {
                    next
                };
                if start > block_start {
                    // The block stays in the list, shortened to the front.
                    (*block).size = start - block_start;
                    (*block).next = after;
                } else {
                    *link = after;
                }
                self.used += size;
                return Some(start as *mut u8);
            }
        }
        None
    }
```

Rust notes. `*mut FreeBlock` is a **raw pointer**: like a C pointer, with no lifetime and no borrow checking, and dereferencing it (`*block`) is only allowed in `unsafe`. `Layout` is Rust's description of a request: a size and an alignment. Everything is in 16-byte units (`UNIT`), so a leftover is either zero or big enough to be a free block itself, with no unusable slivers.

**The kernel's heap** lives at `0xFFFF_C000_0000_0000`, starts at 1 MiB, and grows by mapping fresh frames at its end, at least 1 MiB at a time, up to 256 MiB (`HEAP_INITIAL`, `HEAP_GROWTH`, `HEAP_MAX`). It is registered as Rust's allocator:

`kernel/kernel64/src/mm.rs:674-677`
```rust
/// What `alloc` - Box, Vec, String, ... - uses for memory.
#[global_allocator]
static HEAP: KernelHeap =
    KernelHeap { state: IrqLock::new(HeapState { heap: Heap::empty(), end: HEAP_START }) };
```

**Each CPU's small blocks** (K200, entry 305). An allocation of up to 512 bytes is rounded to a power of two from 16 to 512, its class, and aligned to its size, so any block of a class serves any request of it:

`heap/src/magazines.rs:17-28`
```rust
/// The class an allocation of `size` bytes aligned to `align` falls in,
/// if it is small enough to have one.
pub fn class_of(size: usize, align: usize) -> Option<usize> {
    let needed = size.max(align).max(SMALLEST).checked_next_power_of_two()?;
    let class = (needed / SMALLEST).trailing_zeros() as usize;
    (class < CLASSES).then_some(class)
}

/// A class's size, which is also its blocks' alignment.
pub fn class_size(class: usize) -> usize {
    SMALLEST << class
}
```

Each CPU keeps up to 16 free blocks per class. A small `alloc` takes from its own CPU's stack under that CPU's lock only; when empty, it takes 8 from the heap at once under the heap's lock:

`kernel/kernel64/src/mm.rs:685-715`
```rust
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        // Small: from this CPU's own blocks (K200), filled from the heap
        // a few at a time; no shared lock most of the time.
        if let Some(class) = magazines::class_of(layout.size(), layout.align()) {
            let mut cache = CPU_HEAP[mmu_cpu()].lock();
            if let Some(block) = cache.take(class) {
                return block as *mut u8;
            }
            let size = magazines::class_size(class);
            // SAFETY: a power of two from 16 to 512, aligned to itself.
            let whole = unsafe { Layout::from_size_align_unchecked(size, size) };
            let mut state = self.state.lock();
            let mut first = None;
            for _ in 0..REFILL {
                let pointer = match state.heap.allocate(whole) {
                    Some(pointer) => pointer,
                    None if first.is_none() && state.grow(HEAP_GROWTH) => continue,
                    None => break,
                };
                match first {
                    None => first = Some(pointer),
                    Some(_) => {
                        if cache.keep(class, pointer as usize).is_err() {
                            state.heap.deallocate(pointer, whole);
                            break;
                        }
                    }
                }
            }
            return first.unwrap_or(ptr::null_mut());
        }
```

A small `dealloc` keeps the block on its CPU's stack; when that is full, half go back to the heap.

**The heap gives back** (K85, entry 268). When a free block at the heap's end reaches 2 MiB, `dealloc` only sets a flag: it runs with the heap locked and often with interrupts off, and unmapping needs every CPU. On the way out of the next system call, `trim_heap` gives every CPU's kept blocks back first (one kept block at the heap's end would hold the whole tail), takes the tail out of the free list, unmaps it 64 pages at a time, tells every CPU to forget them, and frees the frames:

`kernel/kernel64/src/mm.rs:787-806`
```rust
pub fn trim_heap() -> usize {
    if !TRIM_WANTED.swap(false, Ordering::Relaxed) {
        return 0;
    }
    // The CPUs' small blocks (K200) back to the heap first: one kept at
    // the heap's end would keep the whole tail from being given back.
    for cpu in &CPU_HEAP {
        let mut cache = cpu.lock();
        let mut state = HEAP.state.lock();
        for class in 0..magazines::CLASSES {
            let size = magazines::class_size(class);
            // SAFETY: as in alloc.
            let whole = unsafe { Layout::from_size_align_unchecked(size, size) };
            while let Some(block) = cache.take(class) {
                // SAFETY: a block alloc took from the heap with this
                // layout, kept by this CPU and handed to no one since.
                unsafe { state.heap.deallocate(block as *mut u8, whole) };
            }
        }
    }
```

The kernel's pages are global (they survive a CR3 reload on x86), so the x86 shootdown for them flips CR4.PGE, which makes every CPU forget everything (`tlb.rs`, `forget_all`).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The first allocator | A linked list, first fit, merging | Something faster: "I wanted the first one to be something I could hold entirely in my head" (entry 004) |
| When the heap gives back | After a system call, at 2 MiB or more | In `dealloc`: it runs with the heap's lock held, often with interrupts off, and unmapping needs every CPU (entry 268) |
| What a CPU keeps | Up to 16 blocks of each of 6 classes, to 512 bytes | Bigger blocks too: few, and they would hold whole pages away from the heap's tail (entry 305) |
| A class's blocks | Aligned to their size | Any alignment: a block could not serve every request of its class (entry 305) |
| Refill and spill | 8 at a time, half when full | One at a time: the heap's lock every time a CPU runs out, which is what was to be avoided (entry 305) |
| Blocks kept and the heap's tail | Every CPU's blocks given back before a trim | Leaving them: one block at the end keeps megabytes from the frames (entry 305) |

Entry 305 also records a bug worth remembering: a shared counter of "bytes the CPUs keep", written on every small allocation, made AArch64's IPC round trip 15% slower. The count was removed; `heap_usage` adds up the CPUs' stacks when asked.

### See it work

Host, on any machine with Rust (seconds):

```
cd heap && cargo test
```

It ends `test result: ok. 23 passed` (checked for this chapter), among them `randomized_stress` (entry 004's 20,000-step random test, checking after every step that nothing overlaps and everything merges back), `merges_with_both_neighbours`, `a_free_tail_is_given_back` and `blocks_are_kept_taken_and_half_given_back`.

TheTaaJ, every boot:

```
[selftest] heap: Box, Vec, String; grew from N KiB to M KiB
[selftest] heap: gave back N KiB it no longer used, and grew again
```

At the shell, `mem` prints `kernel heap: N KiB used of M KiB` on its second line.

### Read more

- [004 Memory: Page Tables, a Frame Allocator and a Heap](../docs/journal/004-memory-page-tables-frames-heap.md)
- [268 Memory: no panic for want of it, objects counted, and a signal before it runs out](../docs/journal/268-memory-1.md)
- [305 Each CPU's own small blocks in the kernel heap, and private mappings copied on write](../docs/journal/305-memory-7.md)

---

## 6. Memory objects: the kernel's unit of memory

### The idea

A microkernel moves most work into separate programs, and those programs need to share data. Small messages can be copied. Big data (a screen of pixels, a file's contents, a disk buffer) cannot be copied cheaply. The answer in many microkernels is a kernel object that *is* some memory: a list of frames, reached through a **handle** (a capability; see [07-ipc-and-capabilities](07-ipc-and-capabilities.md)). Whoever holds the handle may map those frames into its address space; two processes mapping the same object see the same bytes. Mach called these memory objects, Zircon calls them VMOs.

The hard question is **lifetime**. If the frames were freed when the last handle closed, a process could map an object, close the handle, and keep a mapping of frames that were freed and given to someone else: reading another process's data.

### An analogy

A shared notebook kept in a library. A library card (the handle) lets you borrow it; taking it to your desk (mapping) lets you read and write in it, and anyone at another desk with the same notebook sees your writing at once. The notebook is not pulped while anyone still has it on their desk, even if they returned their card. The analogy stops at "at once": in a real library two people cannot have one notebook on two desks.

### How TheTaaJ does it

`kernel/kernel64/src/memory_object.rs:193-214`
```rust
pub struct MemoryObject {
    frames: Vec<PhysAddr>,
    owned: bool,
    /// Extra page flags for every mapping - caching, for devices.
    pub cache: Flags,
    /// The account its pages are counted against, if any: its maker's
    /// (MEMORY_CREATE). They are given back when it goes.
    account: Option<Arc<Account>>,
    /// Its maker's priority (MEMORY_CREATE), for a program started from
    /// it: a child takes its parent's `nice` (K190, journal entry 130).
    maker_priority: Option<i64>,
    /// Its writable mappings, and SEALED (J58): sealed, no writable
    /// mapping can be made again. One word, so that a seal and a writable
    /// mapping cannot both pass their checks at once.
    writers: AtomicU64,
    /// Whether it can be sealed: only plain memory. A device's, or DMA
    /// memory, can be written by hardware or the kernel whatever the
    /// mappings say.
    sealable: bool,
    /// A paged object's pages (K88); None for every other.
    paged: Option<Box<Paged>>,
}
```

There are four kinds: plain memory (`new`), contiguous memory for DMA (`contiguous`), a device's fixed physical memory such as the framebuffer, which owns nothing (`device`, `owned: false`), and a paged object whose pages come from a program as they are touched (`paged`, section 19).

Making a plain object takes its frames 2 MiB at a time while it can (for big pages, section 4), outside the kernel's reserve, and zeroes them after the allocator's lock is let go:

`kernel/kernel64/src/memory_object.rs:224-239`
```rust
    /// `pages` fresh, zeroed frames. None if memory runs out.
    pub fn new(pages: u64) -> Option<MemoryObject> {
        let mut object = MemoryObject {
            frames: Vec::new(),
            owned: true,
            cache: Flags::NONE,
            account: None,
            maker_priority: None,
            writers: AtomicU64::new(0),
            sealable: true,
            paged: None,
        };
        // The list's room first, refused rather than a panic if the heap
        // has none (K85); then a program's frames, outside the kernel's
        // reserve.
        object.frames.try_reserve_exact(pages as usize).ok()?;
```

`kernel/kernel64/src/memory_object.rs:274-292`
```rust
        mm::with_frames(|frames| {
            // 2 MiB at a time while it can (K93): 512 frames side by side,
            // which a mapping can then map as one big page.
            while pages - object.frames.len() as u64 >= BIG_FRAMES && frames.program_can_take(BIG_FRAMES as usize) {
                let Some(block) = frames.allocate_block(BIG_PAGE_ORDER as usize) else { break };
                object.frames.extend((0..BIG_FRAMES).map(|n| PhysAddr::new(block.as_u64() + n * PAGE_SIZE)));
            }
            while (object.frames.len() as u64) < pages {
                let frame = frames.allocate_for_program()?;
                object.frames.push(frame);
            }
            Some(())
        })?;
        for &frame in &object.frames {
            // SAFETY: a fresh frame of this object's, through the direct
            // map. Zeroed: whatever the last owner left there must not leak.
            unsafe { phys_to_virt(frame).as_mut_ptr::<u8>().write_bytes(0, PAGE_SIZE as usize) };
        }
        Some(object)
```

That order is the fix of entry 286. The frames used to be zeroed *inside* `with_frames`, whose lock turns interrupts off. Making `bigobj`'s 1.5 GiB object took 1.46 s, and in that time CPU 0 took no timer tick, woke no sleeper, and every other CPU wanting a frame waited. The kernel's new "no tick" line found it:

```
[clock] CPU 0 had no tick for 1470 ms
bigobj: 1536 MiB made in 1464 ms, mapped in 4142 us, ...
```

Under host load the gap reached 2970 ms and a service missed its 2-second watchdog. Nobody can see the frames before `memory_create` puts the object in a handle table, so zeroing them later with interrupts on is safe. (Entry 286 notes the same pattern remains when an object is dropped: `Drop` frees every frame under the lock; one 390 ms gap was seen once and left to be watched.)

Rust notes. `Vec::try_reserve_exact` asks for room and returns an error instead of panicking when the kernel heap has none; `.ok()?` turns that error into `None` and returns it. `frames.allocate_for_program()?` inside the closure does the same: the closure returns `Option<()>`, and the outer `?` after `with_frames(...)` passes a failure on. If the object is half made when that happens, it is dropped, and its `Drop` gives back what it had:

`kernel/kernel64/src/memory_object.rs:632-642`
```rust
        if let Some(account) = &self.account {
            account.uncharge(self.frames.len() as u64);
        }
        if self.owned {
            mm::with_frames(|frames| {
                for &frame in &self.frames {
                    frames.free(frame);
                }
            });
        }
    }
```

Rust notes. **`Drop`** is the trait whose one method runs when a value goes away. Nobody calls it by hand. That is what makes "the frames are freed when the last reference goes" automatic: objects are held in **`Arc`** (atomically reference-counted pointers), and when the last `Arc` is dropped, the object's `Drop` runs.

**Size.** One object may be up to 4 GiB (`abi::MEMORY_MAX`, K93); it was 16 MiB in entry 038's time and 512 MiB from entry 096. The object keeps one 8-byte word per page, so a 4 GiB object costs 8 MiB of kernel heap; that, and "4 GiB is above every model Era 8 names", is why the limit is not higher (entry 272).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| When frames are freed | When the last handle *and* the last mapping are gone | When the last handle closes: a mapping could outlive its frames, a use-after-free across processes (entry 011) |
| Device memory | An object that names fixed physical addresses and owns nothing | Treating it like RAM: unmapping would free frames the kernel never allocated (entry 011) |
| The largest object | 4 GiB | No limit but the process's memory limit: a word per page of kernel heap, 8 MiB at 4 GiB (entry 272) |
| Zeroing a new object | After the allocator's lock is let go | Inside it: interrupts off for as long as zeroing takes, 1.46 s for 1.5 GiB (entry 286) |

### See it work

TheTaaJ, every boot: `echoc` lends `echod` three pages, `echod` upper-cases text in place, and `echoc` sees the change. The boot log has `[echoc] shared three pages with echod; it wrote, we read - no copies`.

`make bigmem64-test` runs `bigobj` (section 4). Typing `bigobj` at the shell (with `make run64 RUN_MEMORY=4G` after `make run-disk`) gives the `bigobj: ... MiB made in ... ms, mapped in ... us` line; with entry 286's fix there should be no `[clock] CPU 0 had no tick` line beside it.

### Read more

- [011 Memory Objects, and a Text Console Drawn in Ring 3](../docs/journal/011-memory-objects-and-a-ring-3-console.md)
- [272 Memory objects up to 4 GiB, and a program's data copied only when written](../docs/journal/272-memory-4.md)
- [286 A memory object was zeroed with interrupts off](../docs/journal/286-watchdog-under-load.md)

---

## 7. Mapping objects, and shared memory between programs

### The idea

Mapping an object means writing page-table entries in a process's tree that point at the object's frames. Three questions decide the design: *where* in the address space (who picks the address), *with what permissions*, and *what keeps the frames alive*. Shared memory between programs is then just two processes mapping one object; the bytes move without copying and without system calls once both are mapped.

### An analogy

Two offices with a window into the same shared archive room. The building manager decides where on each office's wall the window goes, and whether it is a hatch you can reach through (writable) or a pane of glass (read-only). The analogy stops at the glass: here even "looking" is enforced by the hardware page by page.

### How TheTaaJ does it

**The kernel chooses the address.** A process's lower half has a **mapping area**, `0x0000_1000_0000_0000` to `0x0000_7000_0000_0000`, recorded by `Regions`: a sorted list, first fit, and one unmapped **guard page** after every region, so running off the end of a buffer faults instead of landing in the next one:

`kernel/kernel64/src/regions.rs:77-93`
```rust
    /// The first place at or after `from` with room for `size` bytes and
    /// a guard page after them, none of it in a region or its guard.
    fn fit(&self, size: u64, align: u64, from: u64) -> Option<u64> {
        // Starts on a multiple of `align` (K93's 2 MiB pages; a page else).
        let up = |at: u64| at.checked_add(align - 1).map(|a| a & !(align - 1));
        let mut start = up(from)?;
        for (range, _) in &self.used {
            if range.end + PAGE <= start {
                continue; // wholly before, its guard too
            }
            if start.checked_add(size + PAGE)? <= range.start {
                return Some(start);
            }
            start = up(start.max(range.end + PAGE))?; // past it and its guard
        }
        (start.checked_add(size + PAGE)? <= self.area.end).then_some(start)
    }
```

Finding which region holds an address is a binary search (`partition_point`) over the sorted list.

**What a region holds.** Each region records either an object mapping or reserved memory (section 9). An object mapping holds an `Arc` of the object, and a writable one is counted in the object (for sealing, section 14):

`kernel/kernel64/src/process.rs:61-90`
```rust
/// What a region of the mapping area holds.
enum Mapping {
    /// A memory object, every page mapped when it was. The region holds
    /// a reference, so the frames outlive any handle while mapped.
    /// (Held, never read: dropping it is what frees the frames.)
    Object(#[allow(dead_code)] ObjectMapping),
    /// Reserved memory (MEMORY_RESERVE): each page filled when first
    /// touched, with a frame of the process's own; what each page
    /// allows, as MEMORY_PROTECT last said (protections.rs).
    Reserved(Protections),
}

/// A mapping's reference to its object; a writable one is counted in
/// the object while it lives, so that the object cannot be sealed under
/// it (J58).
struct ObjectMapping {
    object: Arc<MemoryObject>,
    writable: bool,
    /// Copy-on-write (K201): its pages are the object's, read-only,
    /// until written; then the process's own (OWNED).
    private: bool,
}

impl Drop for ObjectMapping {
    fn drop(&mut self) {
        if self.writable {
            self.object.writable_unmapped();
        }
    }
}
```

Rust notes. This is an **enum that carries data**: each variant can hold different fields. `match` on it forces every place that looks at a region to handle both kinds. Entry 096 points out the second idiom here, "a value held only so it gets dropped": the `Arc` inside is never read; holding it keeps the frames alive, and dropping it is what frees them. The compiler warns about a field nobody reads, hence `#[allow(dead_code)]`.

**Permissions.** The handle's rights decide: a handle with only `READ` can only be mapped read-only. Shared memory is never executable:

`kernel/kernel64/src/process.rs:715-739`
```rust
pub fn map_memory(object: &Arc<MemoryObject>, writable: bool, private: bool) -> Result<u64, Error> {
    let process = current().ok_or(Error::InvalidArgument)?;
    // A sealed object is mapped writable by nobody (J58).
    if writable && !object.writable_mapped() {
        return Err(Error::AccessDenied);
    }
    // A copy of a device's page, or of DMA memory, would not be the
    // device's: plain memory only.
    if private && !(object.owned() && object.cache == Flags::NONE) {
        return Err(Error::InvalidArgument);
    }
    let mapping = Mapping::Object(ObjectMapping { object: Arc::clone(object), writable, private });
    let mut mappings = process.mappings.lock();
    // On a 2 MiB boundary if it is that big, so its runs of 512 frames
    // can be big pages (K93).
    let align = if object.size() >= BIG { BIG } else { PAGE_SIZE };
    let start = mappings.allocate_aligned(object.size(), align, mapping).ok_or(Error::OutOfMemory)?;

    // Never executable: shared memory is data. A page another process
    // can write must not be one this process can run (W^X across
    // processes).
    let mut flags = Flags::USER | mm::no_execute() | object.cache;
    if writable {
        flags |= Flags::WRITABLE;
    }
```

The object's pages are mapped without `OWNED`, so tearing down the process frees none of them; the object does that when its last `Arc` goes.

**Unmapping: flush, then free.** Entry 011's ordering rule: the TLB is flushed before frames can be freed, or a stale cached translation could point at a reused frame. Since threads of one program run on several CPUs at once (entry 096), "flushed" means on every CPU (section 11):

`kernel/kernel64/src/process.rs:633-640`
```rust
    drop(mappings);
    crate::tlb::shootdown(&process, range);
    if !taken.is_empty() {
        mm::with_frames(|frames| taken.iter().for_each(|&frame| frames.free(frame)));
        process.account.uncharge(taken.len() as u64);
    }
    drop(mapping); // an object's last reference, maybe: frees its frames
    Ok(0)
```

**Shared memory for bulk data** (entry 018). The first big user was the disk. A message carries at most 1,024 bytes, so reading a block as eight one-sector messages was slow. With `READ_MANY`/`WRITE_MANY`, the client lends the driver a handle to a memory object with each request; the request says only "sectors 800 to 807". The driver checks the object's size with `memory_size` *before* mapping it (copying 16 KiB into a one-page object would fault in the driver), maps it, transfers, unmaps, closes the handle and replies: nothing survives the request. The rights travel with it: for a read the driver's handle has `READ | WRITE`, for a write only `READ`, and the kernel refuses a writable mapping through a handle without `WRITE`. With a block cache on top, `ls` went from 0.57 s to 0.07 s.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who picks the address | The kernel, from a mapping area | The process: every check (aligned? in user space? clear of the program, the stack, other mappings?) would be needed; none is if the kernel hands out addresses (entry 011) |
| Guard pages | One unmapped page after every region | Regions side by side: running off the end of a shared buffer lands silently in the next (entry 011) |
| Executable shared memory | Never | Allowed: would undo the W^X rule across processes (entry 011) |
| A disk request's buffer | A memory object handle carried by every request | Register a buffer once: the driver can be restarted (and lose it), and cannot tell clients apart on one request channel (entry 018) |
| Zero copy into client pages | Not yet: one copy through the driver's DMA buffer | Letting a driver learn physical addresses of client pages: needs an IOMMU to be safe (entry 018) |

### See it work

Host: `regions.rs` tests (`a_base_moves_where_room_is_found_first` among them) in `make kernel64-test`.

TheTaaJ, every boot: `memro` maps an object read-only and writes to it; the kernel kills it. Entry 011's lines (with ASLR the address is now random, entry 255):

```
[process] N "memro" killed: page fault
user write at 0x...: protection violation
```

At the shell (`make run64`), `disk check` runs entry 018's nine checks of the shared-memory path and prints `disk check: all 9 checks passed`; `time ls` prints `took 0.0N s`.

### Read more

- [011 Memory Objects, and a Text Console Drawn in Ring 3](../docs/journal/011-memory-objects-and-a-ring-3-console.md)
- [018 A Faster Disk: Shared Memory and a Block Cache](../docs/journal/018-a-faster-disk.md)

---

## 8. The user heap, and malloc's view

### The idea

A program's heap works the same way as the kernel's; only the source of memory differs. On Unix the classic sources are `brk` (move the end of the data segment) and `mmap` (ask for fresh pages anywhere). C's `malloc`/`free` adds one wrinkle: `free(p)` is told only an address, not a size. So nearly every `malloc` stores each block's size **just in front of the block**.

### An analogy

A coat check: you hand over a coat and get a numbered ticket. When you come back you present only the ticket, so the ticket stub stuck to the hanger has to say which coat and what size of hanger it was on. The analogy stops at the ticket: the 16-byte header is glued to the coat itself, right in front of it.

### How TheTaaJ does it

**One allocator, two sources** (entry 013). The `heap` crate moved out of the kernel unchanged. The kernel feeds it frames it maps itself; a program feeds it memory it gets by system call. Today that call is `memory_reserve` (section 9): address space whose pages get frames only when touched. Each region is at least as big as the heap already is (doubling), between 1 MiB and 4 GiB:

`user/src/allocator.rs:64-75`
```rust
/// Reserves a new region of at least `bytes` and gives it to `heap`.
fn grow(heap: &mut Heap, bytes: u64) -> bool {
    let Some(rounded) = bytes.checked_next_multiple_of(crate::page_size()) else { return false };
    let size = rounded.max(heap.total() as u64).clamp(REGION_MIN, REGION_MAX).max(rounded);
    if size > abi::RESERVE_MAX {
        return false; // bigger than any reservation can be
    }
    let Ok(start) = crate::memory_reserve(size, true) else { return false };
    // SAFETY: just reserved, writable, `size` bytes, used by nothing else.
    unsafe { heap.add_region(start as usize, size as usize) };
    true
}
```

(In entry 013 each region was a memory object of 64 KiB to 16 MiB, mapped and its handle closed at once; entry 096 changed the source to reserved memory.)

**Giving memory back** (entry 102). Freeing 64 KiB or more gives the whole pages inside the merged free block back to the kernel with `MEMORY_DISCARD` (section 10), keeping the block's first 16 bytes where the free list's header lives. It is done *before* the heap's lock is let go: afterwards another thread could be handed those pages, and the discard would wipe what it wrote.

`user/src/allocator.rs:96-110`
```rust
    unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
        self.with(|heap| {
            // SAFETY: the caller's promise - `pointer` came from `alloc`
            // with this layout - is the heap's requirement too.
            let merged = unsafe { heap.deallocate(pointer, layout) };
            // Still under the lock: once it is let go, another thread may
            // be handed these pages, and what it wrote would be lost.
            if layout.size() >= GIVE_BACK_MIN {
                let freed = (pointer as usize, layout.size());
                if let Some((start, length)) = heap::pages_to_give_back(merged, freed, crate::page_size() as usize) {
                    let _ = crate::memory_discard(start as *mut u8, length as u64);
                }
            }
        });
    }
```

**malloc on top** (entry 038). The C library is linked with the same runtime, so `malloc` is that heap under C's names, with a 16-byte header in front of each block holding its size. Sixteen, not eight, because C promises `malloc`'s result is aligned for any type, and `long double` wants 16:

`libc/src/memory.rs:210-217`
```rust
/// The bytes in front of every block of malloc's, where its size and
/// alignment are kept.
const HEADER: usize = 16;
/// Every block starts on a multiple of this. C promises that what
/// malloc returns is aligned for any ordinary type; on x86-64 the
/// strictest of them (long double) wants 16. The header is the same
/// size, so the address after it is as well aligned as the block.
const ALIGNMENT: usize = pieces::ALIGNMENT;
```

`libc/src/memory.rs:503-506`
```rust
#[no_mangle]
pub extern "C" fn malloc(size: usize) -> *mut c_void {
    allocate(size, ALIGNMENT)
}
```

Rust notes. `#[no_mangle]` keeps the symbol's name exactly `malloc`, and `extern "C"` uses C's calling convention, so a C program's call links to this Rust function.

Since entry 038, `malloc` gained small-block classes (blocks of 8 KiB or less come from 64 KiB "pieces" of one size each, `heap/src/pieces.rs`) and per-thread caches; those, and the whole C side, are in [12-the-c-library](12-the-c-library.md). For this chapter the point is entry 102's: each piece sits on a multiple of 64 KiB and starts with a header, so the piece a block belongs to is the block's address with the low 16 bits cleared, and when a piece's last block is freed it goes back to the heap as a 64 KiB free, whose pages then go back to the kernel. Before that, 200,000 freed 48-byte blocks stayed 12 MiB for good.

Because pages are taken only when touched, `malloc` itself almost never fails; running out shows at a store instruction (section 18). A request bigger than any reservation (`RESERVE_MAX`, 64 GiB) returns `NULL`, as C requires.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The heap under malloc | The runtime's existing heap | A second heap written for C: two allocators in one process, and twice the bugs (entry 038) |
| Where a block's size is kept | A 16-byte header in front of the block | A table of address to size (a search on every free); or changing the `heap` crate to remember sizes (every Rust allocation would pay, though it already knows its size) (entry 038) |
| Header size | 16 bytes | 8 bytes: the program's address would be 8 off a multiple of 16 (entry 038) |
| Heap growth | Regions at least as big as the heap (doubling) | Fixed-size regions: each region is separate, with a guard page after it, so regions never merge; doubling keeps their number small (entry 013) |
| Giving back | Only on frees of 64 KiB or more, only what was just freed | A system call on every small free: costs more than the memory (entry 102) |
| One spare piece per size class | Kept | Without it, a program that takes and frees one small block in a loop makes and breaks a piece each time (entry 102) |

### See it work

TheTaaJ, every boot: `heapcheck` (run twice by the kernel's self-test) grows the heap across several regions, frees and reuses, receives a message straight into reserved pages nobody has touched, and refuses a request past the limit cleanly. The log has `[process] N "heapcheck" exited with code 0` (entry 013).

At the shell: `cmem` is entry 038's C program, 28 checks of `string.h` and 15 of `malloc` and its family. `make pages64-test` types `with programs pages`; its checks include "32 MiB malloc'd, touched and freed goes back" and "200 000 blocks of 48 bytes (12.5 MiB) freed give back at least 11 MiB" (entry 102).

### Read more

- [013 A Heap for User Programs, and a File Service in Memory](../docs/journal/013-a-user-heap-and-a-file-service.md)
- [038 Memory and Strings: malloc, free, and the Sixteen Bytes in Front](../docs/journal/038-memory-and-strings.md)
- [102 Memory for big programs, part 1](../docs/journal/102-pages.md)

---

## 9. Reserved memory: pages taken only when touched

### The idea

Big programs ask for far more memory than they use: an 8 MiB thread stack of which a few KiB are touched, a 1 GiB arena of which a corner is filled. If every byte asked for took a frame, a handful of programs would use all of RAM. So operating systems separate **reserving address space** from **committing memory**: a region of addresses is reserved, nothing is mapped, and the first touch of each page causes a **page fault**, which the kernel handles by giving that page a zeroed frame and restarting the instruction. This is **demand paging** for anonymous memory. Linux calls the resulting policy **overcommit**: allocation almost never fails, and running out shows at some ordinary store instruction instead.

A **stack guard page** follows naturally: leave one page under a stack never filled, and an overflow faults.

### An analogy

A hotel that reserves a whole corridor for a conference but only makes up a room when a guest first opens its door. The booking costs nothing; each room costs when used. The analogy stops at the check-out: here a guest can also hand a room back in the middle of the stay (`MADV_DONTNEED`, section 10).

### How TheTaaJ does it

`MEMORY_RESERVE` (call 31, entry 096) records a region in the mapping area as `Mapping::Reserved` and maps nothing:

`kernel/kernel64/src/process.rs:927-940`
```rust
pub fn reserve_memory(size: u64, writable: u64) -> Result<u64, Error> {
    let writable = match writable {
        0 => false,
        1 => true,
        _ => return Err(Error::InvalidArgument),
    };
    if size == 0 || size > abi::RESERVE_MAX {
        return Err(Error::InvalidArgument);
    }
    let process = current().ok_or(Error::InvalidArgument)?;
    let usual = if writable { Access::ReadWrite } else { Access::Read };
    let start = process.mappings.lock().allocate(size, Mapping::Reserved(Protections::new(usual)));
    start.ok_or(Error::OutOfMemory)
}
```

**The fault.** On x86, the page fault handler passes a user-mode fault that is "not present" (or a write to a present page, for copy-on-write) to `fault_in`; instruction fetches are never filled:

`kernel/kernel64/src/arch/x86_64/idt.rs:718-734`
```rust
        // Or a write to a page that is there but read-only: a program's
        // page still shared with its file, copied now (K87).
        let missing = frame.error_code & 1 == 0;
        let written = frame.error_code & 2 != 0;
        if frame.vector == PAGE_FAULT && frame.error_code & 16 == 0 && (missing || written) {
            match crate::process::fault_in(read_cr2(), frame.error_code & 2 != 0) {
                crate::process::Fault::Filled => {
                    crate::signals::on_return(frame);
                    return;
                }
                crate::process::Fault::NotOurs => {}
                fault => {
                    kprintln!("[process] page fault at {:#x} in user mode, for {:#x}", frame.rip, read_cr2());
                    crate::process::out_of_memory(fault);
                }
            }
        }
```

(CR2 holds the faulting address; error-code bit 0 is "present", bit 1 "write", bit 4 "instruction fetch". AArch64 does the same from a data abort in `vectors.rs`.)

`fault_in` tries, in order: copy-on-write (section 15), a paged object (section 19), and then `fill`, with the process's two locks held (mappings, then tables):

`kernel/kernel64/src/process.rs:790-813`
```rust
pub fn fault_in(address: u64, write: bool) -> Fault {
    crate::tracing::point(abi::trace::kind::FAULT, address);
    let Some(process) = current() else { return Fault::NotOurs };
    if write {
        if let Some(fault) = copy_on_write(&process, address) {
            return fault;
        }
    }
    if let Some(fault) = paged_fault(&process, address) {
        return fault;
    }
    let mut shoot = false;
    let fault = {
        let mappings = process.mappings.lock();
        let mut tables = process.tables.lock();
        let Some(tables) = tables.as_mut() else { return Fault::NotOurs };
        fill(&process, &mappings, tables, address, write, &mut shoot)
    };
    if shoot {
        let page = address & !(PAGE_SIZE - 1);
        crate::tlb::shootdown(&process, page..page + PAGE_SIZE);
    }
    fault
}
```

The end of `fill`, for a write to a page with nothing there: charge one page to the process's account (section 18), take a frame from this CPU's store, zero it outside every lock but the process's own, and map it `OWNED`:

`kernel/kernel64/src/process.rs:1105-1129`
```rust
    if fill_big(process, mappings, tables, address, access, flags) {
        return Fault::Filled;
    }
    if !process.account.charge(1) {
        return Fault::OverLimit(process.account.used(), process.account.limit());
    }
    // A program's page: never one of the kernel's reserve (K85); from
    // this CPU's own frames, and zeroed, without the allocator's lock
    // (K69), which only a new page table takes.
    let mapped = mm::program_frame().and_then(|frame| {
        // SAFETY: a fresh frame, through the direct map. Zeroed: what
        // its last owner left there must not be seen.
        unsafe { phys_to_virt(frame).as_mut_ptr::<u8>().write_bytes(0, PAGE_SIZE as usize) };
        if tables.map(VirtAddr::new(page), frame, PageSize::Size4K, flags, &mut mm::LockedFrames).is_err() {
            mm::with_frames(|frames| frames.free(frame)); // no frame left for a page table
            return None;
        }
        Some(())
    });
    if mapped.is_none() {
        process.account.uncharge(1);
        return Fault::NoMemory;
    }
    mmu::commit_mappings();
    Fault::Filled
```

Two threads may touch the same new page at once; the second to take the locks finds it filled and returns `Filled` (`process.rs:1084-1093`). Because the frame is `OWNED`, destroying the tables frees it like any of the process's own pages.

**System calls into untouched memory.** A `read()` into a buffer nobody has touched must fill the pages as the program's own access would. Every copy between the kernel and a program goes through `with_user_pages`, which fills untouched pages and, since entry 102, runs the copy itself as a closure while the process's locks are held (section 10).

**Stacks.** The main stack is reserved too: 8 MiB by default, 64 KiB to 1 GiB if the program's `PT_GNU_STACK` header asks. Thread stacks are reserved: 8 MiB for pthreads (as glibc), 2 MiB for `taaj::thread` (as Rust's std). Every region has an unmapped page on both sides, so a stack overflows into a fault. Entry 096 found the classic "stack clash" while testing this: a frame larger than a page jumps over the guard; Rust probes every page of a big frame, C on TheTaaJ does not yet.

**`mmap`** in libc reserves instead of copying into the heap: anonymous memory costs what is touched, and `munmap` gives every page back.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How memory is given lazily | Reserved regions filled on a page fault | Lazy memory objects: an object is shared between processes, and filling it on a fault in one would need the others' tables too. Reserved memory is one process's own (entry 096) |
| Main stack | Reserved, 8 MiB by default, up to 1 GiB | Mapped whole at start: 8 MiB per program, used or not (entry 096) |
| Running out at a page fault | End the program, with its use and limit in the log | Return an error: there is no one to return it to; the program was writing a byte (entry 096) |
| Running out inside a system call | The call fails with `OutOfMemory` | End the program there: the call's callers may hold locks and an `Arc` of the process that `end_current` (which never returns) would never let go (entry 096) |

### See it work

`make bigmem64-test` (TheTaaJ under QEMU, 4 GB, 4 CPUs; `make aarch64-bigmem-test` for AArch64) types `with files bigmem` and requires `bigmem: N checks, all passed`. Its checks (entry 096): 1 GiB mapped takes under 1 MiB; touching 64 MiB of it takes 64 to 66 MiB; `read()` into an untouched mapping works; 60 threads with 8 MiB stacks (480 MiB reserved) take a few hundred KiB. Then `bigmem big` must print a line matching

```
bigmem: touched 3072 MiB in N s; it took 3072 MiB; every page kept its word: yes; after munmap: 0 MiB
```

(entry 096: 1.9 s on x86 and 2.7 s on AArch64, emulated without KVM), and `bigmem overflow` must end the program with a page fault under its thread's stack.

By hand: `make run-disk`, then `make run64 RUN_MEMORY=4G`, and type the same commands.

### Read more

- [096 A bigger machine: memory taken as it is touched, a limit for each program, and rustc measured](../docs/journal/096-bigger-machine.md)

---

## 10. mprotect, discard, and reservations

### The idea

Programs manage their own memory and expect the kernel to follow. Three Unix calls matter:

- **`mprotect(p, n, prot)`** changes what pages allow: `PROT_NONE` (no access at all), `PROT_READ`, `PROT_READ|PROT_WRITE`. Allocators reserve address space with `PROT_NONE` and open it as they go; guard pages and catching stray writes depend on it.
- **`madvise(p, n, MADV_DONTNEED)`** gives the memory of a range back while keeping the address range; the next touch reads zeros.
- **`munmap`** of part of a mapping.

The difficulty is that protections must apply to pages that do not exist yet (untouched reserved pages have no page-table entry to carry flags), and that changing a page's flags requires every CPU to forget the old ones.

### An analogy

A tenant's floor of offices (a reservation) with a floor plan on the wall saying which rooms are open, locked, or view-only. Doors already fitted get their locks changed; doors not yet fitted are fitted according to the plan. The analogy stops at "locked": a `PROT_NONE` room here still keeps its furniture, so unlocking it later finds everything where it was.

### How TheTaaJ does it

**Protections live in the reservation** (entry 102). Each reservation keeps its usual access and a sorted list of ranges that differ; changing a range splits the ranges it cuts and merges neighbours with the same access, so putting a range back leaves nothing behind:

`kernel/kernel64/src/protections.rs:52-72`
```rust
pub struct Protections {
    /// The access of every page not in `changed`.
    usual: Access,
    /// Sorted, not overlapping, not touching another of the same
    /// access, and never `usual`.
    changed: Vec<(Range<u64>, Access)>,
}

impl Protections {
    pub fn new(usual: Access) -> Protections {
        Protections { usual, changed: Vec::new() }
    }

    /// The access of the page `address` is in.
    pub fn at(&self, address: u64) -> Access {
        let n = self.changed.partition_point(|(range, _)| range.start <= address);
        match n.checked_sub(1).map(|n| &self.changed[n]) {
            Some((range, access)) if range.contains(&address) => *access,
            _ => self.usual,
        }
    }
```

A fault on an untouched page asks `Protections::at`; a page with no access is never filled, so touching it is SIGSEGV, as on Unix.

**`PROT_NONE` on a touched page** is the clever part. Unmapping it would lose the bytes, and `mprotect(PROT_NONE)` followed by `mprotect(PROT_READ|PROT_WRITE)` must give them back. So the page stays mapped *without `USER`*: present for the kernel, refused to the program by the CPU, and refused by every system call because `with_user_pages` has always demanded `USER`:

`kernel/kernel64/src/process.rs:942-955`
```rust
/// The flags of a touched page of reserved memory with `access`. A
/// page with no access keeps its frame, mapped for the kernel only:
/// without USER the CPU refuses the program any access, and every
/// system call refuses it too (`user_pages` asks for USER) - and its
/// bytes are still there when access comes back.
fn reserved_flags(access: Access) -> Flags {
    let mut flags = Flags::OWNED | mm::no_execute();
    match access {
        Access::None => {}
        Access::Read => flags |= Flags::USER,
        Access::ReadWrite => flags |= Flags::USER | Flags::WRITABLE,
    }
    flags
}
```

`protect_memory` (`MEMORY_PROTECT`, call 43) splits any big page in the range, updates the record, re-maps each touched page to the same frame with the new flags, and then tells every CPU (`process.rs:693-735`).

**Discarding** (`MEMORY_DISCARD`, call 44) does for a range what unmapping does for a whole reservation: pages out of the tables, every CPU told, then frames freed and uncharged. The reservation stays:

`kernel/kernel64/src/process.rs:741-759`
```rust
pub fn discard_memory(start: u64, length: u64) -> Result<u64, Error> {
    let process = current().ok_or(Error::InvalidArgument)?;
    let mappings = process.mappings.lock();
    let range = reserved_range(&mappings, start, length)?;
    let taken = {
        let mut tables = process.tables.lock();
        let tables = tables.as_mut().ok_or(Error::InvalidArgument)?;
        // A big page only partly given back is split first (K91).
        split_big(tables, &range, false)?;
        unmap_range(tables, range.clone())
    };
    drop(mappings);
    if !taken.is_empty() {
        crate::tlb::shootdown(&process, range);
        mm::with_frames(|frames| taken.iter().for_each(|&frame| frames.free(frame)));
        process.account.uncharge(taken.len() as u64);
    }
    Ok(0)
}
```

In libc, `madvise(MADV_DONTNEED)` is `MEMORY_DISCARD`, and `munmap` of part of a mapping is discard plus `PROT_NONE`: the memory goes back and touches fault, but the address space stays until the whole mapping goes.

**The unmap race** (entry 102). Until then a system call found the physical pages of a user buffer under the process's locks, let the locks go, then copied. In between, another thread could unmap the buffer, its frames be given to someone else, and the copy land in memory no longer the program's. `with_user_pages` now runs the copy as a closure *while* the locks are held:

`kernel/kernel64/src/process.rs:3197-3211`
```rust
/// `with_user_pages`' work, with the process's locks held.
fn user_pages_locked<R>(process: &Arc<Process>, pointer: u64, end: u64, write: bool, shoot: &mut bool, work: impl FnOnce(&[(u64, usize)]) -> R) -> Result<R, Error> {
    let mappings = process.mappings.lock();
    let mut tables = process.tables.lock();
    let tables = tables.as_mut().ok_or(Error::BadAddress)?;
    let mut pieces = Vec::new();
    let mut address = pointer;
    while address < end {
        let physical = user_page(process, &mappings, tables, address, write, shoot)?;
        let chunk = (PAGE_SIZE - address % PAGE_SIZE).min(end - address);
        pieces.push((physical, chunk as usize));
        address += chunk;
    }
    Ok(work(&pieces))
}
```

Rust notes. `work: impl FnOnce(&[(u64, usize)]) -> R` is a **closure parameter** that may be called once. The lock guards `mappings` and `tables` live in this function's frame; the closure runs while they exist and cannot take them out. Entry 102: "the borrow checker stops the closure from smuggling the page list out past the guard. That is the bug J30 was, now unrepresentable." Unmapping, discarding and protecting all take the mappings lock first, so none can come between finding a frame and copying to it.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| `PROT_NONE` on a touched page | Mapped for the kernel only (no `USER`) | Unmapped: would lose the bytes that `mprotect` back must return (entry 102) |
| Where protections live | In the reservation, as well as in page tables | Only in page tables: untouched pages have no entry; filling a big `PROT_NONE` range to hold its flags defeats reserving (entry 102) |
| Record format | Ranges that differ from the usual access | A flag per page: costs per page of every reservation (entry 102) |
| `munmap` of part | Discard plus `PROT_NONE`; address space kept | Splitting a reservation: a region list that splits and merges, for address space that is cheap (128 TiB) (entry 102) |
| `MADV_DONTNEED` on a mapped file | Reads back zeros | The file's bytes, as on Linux: a mapping here was a private copy read in once, and the kernel does not know files (entry 102) |
| `PROT_EXEC` | Refused (EACCES) | Allowed: no JITs yet, and W^X stays (entry 102) |

### See it work

Host: `protections.rs` has 7 tests (a guard page and a read-only stretch, splitting and joining, back to the usual access), in `make kernel64-test`.

TheTaaJ: `make pages64-test` and `make aarch64-pages-test` boot with a disk holding `pages` and type `with programs pages`. The script requires `pages: N checks, all passed`, where N is the number of `check(` calls in `pages.c` less one (118 today; entry 102 began with 54). Entry 102's race check prints a line like `pages: 9168 copies went in, 10832 were refused` (the two add up to 20000): a thread discards, protects and unprotects a page 20,000 times while the main thread `getrandom`s into it, and every copy must either go in whole or be refused whole. At the shell, `mem` before and after `with programs pages` shows memory back where it was.

### Read more

- [102 Memory for big programs, part 1: mprotect for real, memory given back, a heap that returns it, and copies that cannot race an unmap](../docs/journal/102-pages.md)

---

## 11. The TLB: shootdowns, and PCIDs that survive a switch

### The idea

The **TLB** caches translations. It is not kept coherent with the page tables by the hardware: change or remove an entry, and a CPU may keep using its cached copy until told to forget it (`invlpg` on x86 for one page, `tlbi` on AArch64). On a machine with several CPUs, each has its own TLB. If a thread on CPU 1 unmaps a page while another thread of the same program runs on CPU 2, CPU 2 may still read and write it. If the frame is then freed and reused, that thread writes into someone else's memory. So unmapping is three steps: remove the entry, make **every** CPU that might hold it forget, and only then free the frame. On x86, `invlpg` affects only the CPU running it, so the others must be interrupted: a **TLB shootdown**. AArch64's `tlbi ... is` broadcasts to every CPU in hardware.

The other side of the TLB is cost. Loading a new CR3 on x86 makes the CPU forget all non-global entries. Switching between two programs and back then pays a page-table walk for every page touched again. **Tagged TLBs** fix this: x86's **PCID** (process-context identifier, 12 bits of CR3) and AArch64's **ASID** (address space identifier, bits 48-55 of TTBR0) label each cached entry with an address-space number, so entries of several address spaces live side by side and a switch need not forget.

### An analogy

Delivery drivers who each keep a notebook of routes. When a building is demolished, the dispatcher must phone every driver who might have its route in their notebook before the plot is sold, or a driver will deliver to the new owner. Tags are colour-coded notebook pages per customer: switching customers means turning to that colour, not tearing out the notebook. The analogy stops at the phone call: the dispatcher here waits, spinning, until every driver has said "done".

### How TheTaaJ does it

**Shootdown** (entry 096, extended by entry 273):

`kernel/kernel64/src/tlb.rs:69-103`
```rust
    pub fn shootdown(process: &Process, pages: Range<u64>) {
        let were_enabled = arch::disable_interrupts();
        let me = arch::cpu();
        let root = process.root();
        // A new generation before the CPUs are chosen: one that starts
        // running the tables after this forgets (spaces.rs).
        process.space().moved_on();
        // The removals must be seen before the CPUs are chosen: a CPU
        // that loads the tables after this sees them.
        core::sync::atomic::fence(Ordering::SeqCst);
        let running = crate::threads::cpus_running(root);
        let others = running.without(me);
        for (cpu, pending) in PENDING.iter().enumerate() {
            if others.contains(cpu) {
                {
                    let mut asked = PAGES[cpu].lock();
                    *asked = asked.start.min(pages.start)..asked.end.max(pages.end);
                }
                pending.store(true, Ordering::SeqCst);
            }
        }
        if !others.is_empty() {
            arch::interrupt_controller().send(others, arch::irq::CrossCpu::FlushTlb);
        }
        if running.contains(me) {
            forget(pages);
        }
        while PENDING.iter().enumerate().any(|(cpu, pending)| others.contains(cpu) && pending.load(Ordering::SeqCst)) {
            // Another CPU may be waiting on this one, with its
            // interrupts off too: answer it here.
            answer();
            core::hint::spin_loop();
        }
        arch::restore_interrupts(were_enabled);
    }
```

Only the CPUs whose active root is this process's tables are interrupted. Each forgets the pages page by page (`invlpg`) up to 32, or reloads CR3 for more. The sender waits with interrupts off (so it cannot move to another CPU) and holds no lock: a CPU waiting for a lock the sender held, with its own interrupts off, would never answer. Two CPUs shooting at each other answer each other while they wait.

Rust notes. `AtomicBool` and friends are values that several CPUs may read and write at once without a lock. `Ordering::SeqCst` is the strongest **memory ordering**: all CPUs agree on one order of these operations. `#[cfg(target_arch = "x86_64")] mod x86 { ... }` compiles that module only for x86; on AArch64 `shootdown` is an empty function, because `mmu::flush` already broadcast:

`kernel/kernel64/src/arch/aarch64/mmu.rs:406-412`
```rust
pub fn flush(virt: u64) {
    // SAFETY: only discards remembered translations. The instruction
    // takes the page number; `dsb` waits until every CPU has done it.
    unsafe {
        asm!("tlbi vaae1is, {}", "dsb ish", "isb", in(reg) (virt >> 12) & 0xFFF_FFFF_FFFF, options(nostack, preserves_flags));
    }
}
```

**Kernel stacks never unmapped.** For the same reason, a kernel thread's stack, once mapped, stays mapped and is reused by the next thread (`mm.rs:782-791`): "Never unmapping means there is nothing to forget."

**Tags** (K71, entry 273). Each process gets a tag from a pool of 255 while it lives; tag 0 is the kernel's tables and any process past the 255th, forgotten at every switch as before. Each CPU records, per tag, which address space last used it and at which generation:

`kernel/kernel64/src/spaces.rs:120-133`
```rust
/// This CPU is about to run `space` (its tables already marked as this
/// CPU's in threads.rs): its tag, and whether the CPU must first forget
/// what it holds under it.
pub fn enter(cpu: usize, space: &Space) -> (u16, bool) {
    if space.tag == 0 {
        return (0, true);
    }
    let now = (space.id, space.generation.load(Ordering::SeqCst));
    let mut records = RECORDS[cpu].lock();
    let record = &mut records[usize::from(space.tag)];
    let forget = *record != now;
    *record = now;
    (space.tag, forget)
}
```

The switch loads the tables with the tag, and with bit 63 of CR3 set ("keep what is remembered") unless `forget`:

`kernel/kernel64/src/arch/x86_64/mmu.rs:285-287`
```rust
pub unsafe fn activate_space(root: u64, tag: u16, forget: bool, user_root: u64) {
    let value = if tags_on() { root | u64::from(tag) | if forget { 0 } else { CR3_KEEP } } else { root };
    asm!("mov cr3, {}", in(reg) value, options(nostack, preserves_flags));
```

Two things can make a tag's entries stale. The tag passed to another process: the record names the old space's id, never reused, so the next switch forgets. And, on x86, pages taken out while a CPU was running *another* process: the shootdown only interrupts CPUs running the tables now, so it first moves the space to a new generation (`moved_on`, above), and a CPU that ran it earlier sees a different generation and forgets. Entry 273 explains why the ordering is safe: the shootdown moves the generation, then reads which CPUs run the tables; a switch marks that it runs them, then reads the generation; both are `SeqCst`, so "either the shootdown sees the CPU, and interrupts it, or the CPU sees the new generation, and forgets."

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who is told | CPUs whose active root is the process's tables | Every CPU: correct, but an interrupt for each unmap on every idle CPU (entry 096) |
| How they forget | Up to 32 pages one by one, else the whole PCID | Always page by page: a big `munmap` would be thousands of `invlpg`s with interrupts off (entry 273). (Entry 096 first reloaded CR3 for every shootdown.) |
| Tags | A global pool of 255, one per live process | Per-CPU tags handed out at switch time, as Linux does on x86: AArch64 may share a TLB between CPUs, where per-CPU numbering is wrong; one scheme for both (entry 273) |
| Pool runs out | Tag 0: forgotten at every switch | Taking tags back from running processes: every CPU told, for a case of 255 live programs (entry 273) |
| What a CPU records | (space id, generation) per tag | The root's physical address: a dead process's root can be a new one's, with old entries under the tag (entry 273) |

### See it work

`make bigmem64-test` types `bigmem shoot`: one thread reads a page in a loop while the main thread unmaps it from another CPU, and the reader must be killed at once. Entry 096's experiment with `tlb::shootdown` returning early: the reader "went on reading the unmapped page for a whole second, on its CPU's stale translation".

Every boot prints, from the self-test:

```
[selftest] spaces: every TLB tag given back; N switches kept what the TLB held, M forgot it (no PCIDs on this CPU: every switch forgets)
```

The suffix appears on QEMU's default PC CPU, which has no PCIDs. With `make run64 TAAJ_CPU=max` the boot says `[memory] PCIDs on: a switch between programs keeps what the TLB remembers of each`; `TAAJ_CPU=max make smp64-test` runs a test that way. Entry 273's `ipcbench` measurement: a round trip between two programs on one CPU about 3% faster with PCIDs (2692 against 2756 ns), because `ipcbench` touches few pages between switches.

### Read more

- [096 A bigger machine](../docs/journal/096-bigger-machine.md)
- [273 The shared zero page, and a TLB that survives a switch](../docs/journal/273-memory-5.md)

---

## 12. MAP_SHARED file mappings

### The idea

`mmap(fd, PROT_WRITE, MAP_SHARED)` maps a file so that writes through memory reach the file. "Shared" promises two things: writes reach the file, and every process mapping it sees every other's writes at once. In a monolithic kernel both come from the **page cache**: the file's pages live in kernel memory and are mapped into every mapper; dirty pages are written back later. TheTaaJ's kernel never sees a file: files belong to a user-space file service.

### An analogy

Working on a printed copy of a shared document and typing your changes back into the original at agreed moments (when you save, when you hand the copy back, when you leave). Others see your changes only after you type them back. The analogy stops at "printed": the copy is in memory, and the typing back is `pwrite`.

### How TheTaaJ does it

Entry 103 chose **copy and write back**, in libc. A shared, writable mapping is reserved memory with the file read in, plus a record of where it came from and a `dup` of the descriptor (so a program may close its descriptor right after `mmap`, as Unix programs often do). It is written back at three moments: `msync`, `munmap` (the part being unmapped, before its memory is discarded) and normal exit (an `atexit` handler registered once with `pthread_once`). Write-back never makes the file longer:

`libc/c/mmap.c:78-94`
```c
/* Writes `length` bytes of shared mapping `m` from `from` back to its
 * file - only what came from the file: a mapping never makes the file
 * longer, as on Unix. 0, or -1 with errno. The caller holds the lock. */
static int write_back(const struct mapping *m, char *from, size_t length)
{
    if (m->fd < 0)
        return 0;
    char *start = m->start, *file_end = start + m->file_bytes;
    char *end = from + length < file_end ? from + length : file_end;
    while (from < end) {
        ssize_t n = pwrite(m->fd, from, (size_t)(end - from), m->offset + (from - start));
        if (n <= 0)
            return -1;
        from += n;
    }
    return 0;
}
```

The same entry added `pread` and `pwrite` (read or write at an offset without moving the descriptor's), which the write-back is made of and which Rust's std uses for `read_at`/`write_at`.

This is still the current state for shared *writable* mappings (entry 322 confirms it). Private and read-only file mappings later moved to real shared pages (sections 15 and 21).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How "shared" is done | Copy and write back | Real sharing: the file's pages in memory the kernel maps into every mapper, with the file service as pager. Needs page faults that wait for a user-space service: the same machinery as loading programs page by page. sys/mman.h says another mapper sees a change only once written back (entry 103) |
| What is written back | The whole range | Only changed pages: libc cannot see dirty bits; a MEMORY_DIRTY call could ask the kernel later. For files mapped today (a link's output, a few MiB) writing all is cheap (entry 103) |
| How far | Only as far as the file went | Past the end: POSIX says writing past the end through a mapping does not lengthen the file (entry 103) |
| When at exit | Through `atexit` | On every kind of end: a program killed by a signal, or calling `_exit`, loses what it did not `msync` (entry 103) |

### See it work

`make pages64-test` (and `aarch64-pages-test`): entry 103's 23 new checks in `pages.c` include "changes are not in the file before `msync` and are after it", "a byte written past the end of the file doesn't make the file longer", "a change after the descriptor was closed reaches the file at `munmap`", "a private mapping is never written back", and "a child that maps a file, writes and exits without unmapping leaves its bytes in the file". After `with programs pages`, `ls` shows no `p.file` or `p.exit`: the checks clean up after themselves.

### Read more

- [103 Memory for big programs, part 2: shared file mappings that are written back, pread and pwrite, and why programs are not loaded page by page yet](../docs/journal/103-shared-mappings.md)

---

## 13. Programs loaded from their file, and sealed memory

### The idea

Loading a program the naive way copies every page of its file into fresh frames. If the file was itself read into memory first, the program is in memory twice at the moment it starts: for rustc's 182 MB, 364 MB. Unix kernels avoid this by mapping the program's file pages from the page cache directly, read-only for code and constants.

But sharing frames between a program's code and memory someone else can write is a security hole: another program could change this one's code while it runs. The rule TheTaaJ keeps everywhere is **W^X across processes**: no page is both writable by anyone and executable by anyone. To share safely, the memory must be **sealed**: made read-only for good, with no writable mapping left and none possible later, and checked by the kernel. (Linux has the same idea in `memfd` seals.)

### An analogy

A contract that both parties sign and then have notarised: after that, nobody can change a word, whatever pens they hold. Copies can be handed out freely because the notary's seal guarantees they all say the same. The analogy stops at the notary's office: here the "seal" is one bit in an atomic word, checked at the only door through which a pen could come in, which is the mapping call.

### How TheTaaJ does it

**Sealing** (`MEMORY_SEAL`, call 55, J58, entry 270). The object counts its writable mappings in one word, whose top bit means "sealed". A seal succeeds only if the count is zero; a writable mapping succeeds only if the seal bit is clear. Each is one atomic step on the same word, so they cannot both pass:

`kernel/kernel64/src/memory_object.rs:357-378`
```rust
    /// Seals it (J58): no writable mapping from now on. AccessDenied while
    /// one exists; InvalidArgument if it is not plain memory.
    pub fn seal(&self) -> Result<(), abi::Error> {
        if !self.sealable {
            return Err(abi::Error::InvalidArgument);
        }
        match self.writers.compare_exchange(0, SEALED, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => Ok(()),
            Err(SEALED) => Ok(()),
            Err(_) => Err(abi::Error::AccessDenied),
        }
    }

    pub fn sealed(&self) -> bool {
        self.writers.load(Ordering::Acquire) & SEALED != 0
    }

    /// Counts a writable mapping about to be made; false if sealed. Each
    /// true is given back by `writable_unmapped`.
    pub fn writable_mapped(&self) -> bool {
        self.writers.try_update(Ordering::AcqRel, Ordering::Acquire, |n| (n & SEALED == 0).then_some(n + 1)).is_ok()
    }
```

Rust notes. `compare_exchange(expected, new, ...)` writes `new` only if the value is still `expected`, atomically, and returns `Ok(old)` or `Err(actual)`. The `match` treats "already sealed" as success. `try_update` retries a compare-and-swap with a closure until no other CPU got in between, or until the closure returns `None` (here: sealed). The count goes down in `ObjectMapping`'s `Drop` (section 7), which covers an unmap, a failed map, and a process that ends with the mapping still there.

**Sharing the file's pages** (J29). When a program is started from a sealed image, `load_from` maps each page of a read-only segment straight to the object's frame if the whole page is the file's bytes (none zeroed) and its file offset is page-aligned; otherwise it copies as before:

`kernel/kernel64/src/process.rs:1396-1407`
```rust
                // A read-only page that is all the file's - nothing of it
                // zeroed past the file's part - is the sealed object's own
                // frame (J29). Not OWNED: the object frees it, not the
                // tables. Not charged: it is counted already, to whoever
                // made the object.
                // A page with relocations differs from the file's: a copy.
                let whole = (page + PAGE_SIZE).min(segment.virtual_range.end) <= start + length;
                let fixes = image.relocations_in(page);
                let frame = shared
                    .filter(|_| whole && fixes.is_empty())
                    .and_then(|object| whole_page_of(object, offset - (from - page)));
                map_page(page, flags, (from - page) as usize, offset, bytes, frame, fixes)?;
```

The process holds an `Arc` of the object while it lives (`image` in `Process`), so the frames are not freed under it. `taaj::start` and libc's `posix_spawn` seal the image once the file service has filled it (the service unmaps its writable mapping before replying, so the seal is not refused):

`user/src/start.rs:78-83`
```rust
        Ok(size) if size > 0 && size <= abi::PROGRAM_IMAGE_MAX => match crate::memory_create(size) {
            Ok(image) if files.read_into(&path, image) == Ok(size) => {
                // Read-only for good (J58); still mapped writable by the
                // file service, it stays as it was.
                let _ = crate::memory_seal(image);
                image
```

The shell's own path for programs typed at it does not seal yet (it is in `shell.rs`, the desktop lane's file; entry 270), so those programs are still copied. On AArch64, a shared code page gets the instruction-cache maintenance a copied one does (`mmu::code_written`).

**The debugger** wrote breakpoints straight into whatever frame a page maps. In a shared code page that would change the sealed object and every program started from it. Now a debugger's write to a page the program does not own first gives the program a private copy (`own_copy`, `process.rs:296-324`), the same function copy-on-write uses (section 15).

**"Loaded page by page"** in the item's name: what exists today is sharing, not paging. The whole file is still read once into an object by whoever starts the program; what is saved is the second copy. Paging a program in from the file service as it is touched would need the pager of section 19 and is not done.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Sharing a program's pages | Only from a sealed object | Map the object's frames as soon as it is loaded: the shell or file service may still hold a writable handle or mapping, and could change running code (entry 103) |
| Who may seal | Anyone with WRITE, when no writable mapping exists | Sealing that downgrades existing writable mappings: walks other processes' tables for a case nobody needs (entry 270) |
| Handles with WRITE after the seal | Left as they are; a writable mapping is refused at `MEMORY_MAP` | Revoking rights in every table that holds the object: the check at the one place a write could come from is enough (entry 270) |
| What can be sealed | Plain memory only | DMA memory: the device writes it whatever the CPU's mappings say (entry 270) |
| What is shared at first | Read-only pages that are all the file's | Writable pages copied on first write: done next, as K87 (section 15) |
| The debugger's breakpoints | A private copy of the page | Refusing breakpoints in shared code: "a debugger that cannot break in code is no debugger" (entry 270) |

### See it work

Every boot, `echoc` checks sealing from ring 3 (refused while writable, refused through a handle without WRITE, a second seal does nothing, a sealed object maps readable and keeps its bytes):

```
[echoc] sealed memory: refused while writable, then never writable again
```

`with programs pages` (in `make pages64-test`) starts itself as a child through `posix_spawn`, which seals; the child holds less at the start of `main` than the parent started by the shell. Entry 270's line:

```
pages: held at the start of main: 1804 KiB started by the shell, 1592 KiB by posix_spawn
```

`make debug64-test` checks that breakpoints still work through the copy.

### Read more

- [103 Memory for big programs, part 2](../docs/journal/103-shared-mappings.md)
- [270 Sealed memory, and programs that share their code with their file](../docs/journal/270-memory-2.md)

---

## 14. Copy-on-write: data copied only when written

### The idea

**Copy-on-write** (COW) shares a page read-only between several users and makes a private copy only when one of them writes. The write faults (the page is mapped read-only), the kernel copies the page into a fresh frame, maps the copy writable for the writer, and restarts the instruction. Unix uses it most famously for `fork`, which would otherwise copy a whole process. TheTaaJ has no `fork` (programs are started fresh, see [06-processes-and-system-calls](06-processes-and-system-calls.md)); it uses COW for two other cases: a program's data pages that come from its sealed file, and **private mappings** (`MAP_PRIVATE`) of a memory object.

### An analogy

A class sharing one textbook on a table. Anyone may read it. The first student who wants to scribble in a chapter photocopies that chapter and scribbles on the copy; the book itself stays clean for everyone else. The analogy stops at the photocopier: here it copies one 4 KiB page at a time, at the moment of the first scribble.

### How TheTaaJ does it

**Program data** (K87, entry 272). At load, a page of a *writable* segment of a sealed image is shared too, read-only, when all of it is the file's bytes. The process records these ranges (`cow` in `Process`):

`kernel/kernel64/src/process.rs:1771-1781`
```rust
                // A writable page is shared read-only until it is written
                // (K87): then it gets a copy of its own.
                if flags.contains(Flags::WRITABLE) {
                    match cow.last_mut() {
                        Some(last) if last.end == virt => last.end += PAGE_SIZE,
                        _ => cow.push(virt..virt + PAGE_SIZE),
                    }
                }
                return tables
                    .map(VirtAddr::new(virt), frame, PageSize::Size4K, flags.without(Flags::WRITABLE) | Flags::USER, frames)
                    .map_err(|_| LoadError::OutOfMemory);
```

**Private mappings** (K201, entry 305). `memory_map(handle, PRIVATE)` maps an object's pages read-only; it needs only READ, since the object is never written. Plain memory only, 4 KiB pages, each copied alone.

**The fault.** A write to a present, read-only page used to be fatal. Since K87 the handlers pass it to `fault_in`, which asks `copy_on_write` first:

`kernel/kernel64/src/process.rs:1162-1194`
```rust
fn copy_on_write(process: &Process, address: u64) -> Option<Fault> {
    // The mappings' lock is held through the copy, so that the mapping
    // cannot be unmapped under it.
    let mappings = process.mappings.lock();
    let ours = process.cow.iter().any(|range| range.contains(&address))
        || (process.private_mappings.load(Ordering::Relaxed) > 0
            && matches!(mappings.find(address), Some((_, Mapping::Object(ObjectMapping { private: true, .. })))));
    if !ours {
        return None;
    }
    let page = address & !(PAGE_SIZE - 1);
    let copied = {
        let mut tables = process.tables.lock();
        let tables = tables.as_mut()?;
        let translation = tables.translate(VirtAddr::new(page))?;
        if translation.flags.contains(Flags::WRITABLE) {
            return Some(Fault::Filled); // copied already, by another thread
        }
        if translation.flags.contains(Flags::OWNED) {
            return None;
        }
        process.own_copy(tables, page, translation.physical, translation.flags | Flags::WRITABLE)
    };
    drop(mappings);
    match copied {
        Ok(_) => {
            mmu::commit_mappings();
            crate::tlb::shootdown(process, page..page + PAGE_SIZE);
            Some(Fault::Filled)
        }
        Err(_) => Some(Fault::NoMemory),
    }
}
```

The copy is `own_copy`: a fresh frame (charged to the process), the page copied into it, the old entry unmapped and flushed, the new one mapped `OWNED`. The shootdown is sent after the locks are let go, because another CPU may be spinning on them with its interrupts off.

Rust notes. `matches!(value, pattern)` is a macro that returns `true` if the value fits the pattern. `ObjectMapping { private: true, .. }` is a **struct pattern**: the field `private` must be `true`, `..` ignores the rest. `tables.translate(...)?` inside a function returning `Option` returns `None` early if there is no translation.

**The kernel's own writes.** A `read()` into a COW page must copy it first. The kernel's copies run with the process's locks held, so a fault inside them cannot be handled; instead `with_user_pages` runs `copy_on_write` over every page it will write *before* taking any lock:

`kernel/kernel64/src/process.rs:3170-3178`
```rust
    // Pages still the sealed file's get their own copies first (K87),
    // before the locks are taken below.
    if write && (!process.cow.is_empty() || process.private_mappings.load(Ordering::Relaxed) > 0) {
        for page in (pointer & !(PAGE_SIZE - 1)..end).step_by(PAGE_SIZE as usize) {
            if let Some(Fault::NoMemory) = copy_on_write(&process, page) {
                return Err(Error::OutOfMemory);
            }
        }
    }
```

**libc's `MAP_PRIVATE`.** `mmap` of a regular file with `MAP_PRIVATE` reads the file once into a new memory object, seals it, and maps it private (or read-only without `PROT_WRITE`). A second private mapping of the same file at the same place, unchanged since (same device, inode, size and modification time), shares the first's object. Since entry 322 libc first asks the file service for a shared copy (section 21) and only falls back to this.

`libc/c/mmap.c:155-161`
```c
    for (size_t i = 0; i < mapping_count; i++) {
        struct mapping *o = &mappings[i];
        if (o->object != NO_OBJECT && o->dev == m.dev && o->ino == m.ino && o->size == m.size
            && o->changed.tv_sec == m.changed.tv_sec && o->changed.tv_nsec == m.changed.tv_nsec
            && o->offset == offset && o->length == rounded) {
            m.object = o->object;
            m.file_bytes = o->file_bytes;
```

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| What is copied on write first | A program's data pages from its sealed file | Child objects and private file mappings in the same step: they need an object over its parent's pages and a fault that looks there; done next as K201 (entry 272) |
| Where the shared ranges are kept | A list in the process, a range per segment | A spare bit in the page-table entry: the ranges are few and the list simpler to read (entry 272) |
| The kernel writing into a shared page | Copy first, before any lock | Let the kernel's copy fault and handle it: the kernel's copies run with locks held (entry 272) |
| K201's form | A private mapping of an object | A child memory object, shareable: a write in one process would have to change every other process's mapping of the child, a reverse map the kernel does not have (entry 305) |
| Sharing a file's pages | Between private mappings in one program | Between programs: needs the file service to hand out one object per file; done in entry 322 (section 21) |
| A private mapping's protection | Kept as mapped: `mprotect` to other fails | Splitting an object's mapping: the kernel maps objects whole (entry 305) |

### See it work

`with programs pages` (in `make pages64-test` and `make aarch64-pages-test`) starts a child from its sealed file that writes into its data, itself and through `read()`; and maps a file privately twice. The test log shows (entries 272 and 305):

```
pages: cow: a written page of the file's data cost 4 KiB; every byte as written
pages: private file mapping: the second cost 0 KiB, a written page 4 KiB
```

Other checks: a written page is seen by the writer and not by the other mapping or the file; a read-only private mapping faults on a write; `mprotect` to other than mapped is EACCES.

### Read more

- [272 Memory objects up to 4 GiB, and a program's data copied only when written](../docs/journal/272-memory-4.md)
- [305 Each CPU's own small blocks in the kernel heap, and private mappings copied on write](../docs/journal/305-memory-7.md)

---

## 15. The shared zero page

### The idea

Fresh anonymous memory must read as zeros. A program that *reads* a page before writing it (a sparse table, a big array checked before it is filled, `calloc`'s promise of zeros) would, with plain demand paging, get a fresh zeroed frame for every page it reads, holding nothing. Every such page is the same page of zeros. So kernels keep one frame of zeros and map it read-only wherever an untouched page is read. The first *write* faults, and only then does the page get a frame of its own: copy-on-write where the "copy" is just zeroing.

### An analogy

A blank form on a stand in a post office: everyone may look at the one sample. Only when you start to fill it in do you take a fresh form of your own from the drawer. The analogy stops at the drawer: here a fresh form is zeroed on the spot, never pre-printed.

### How TheTaaJ does it

The frame is made at boot and never freed:

`kernel/kernel64/src/mm.rs:607-611`
```rust
    // The shared zero page (K92): one frame of zeros, never freed.
    let zero = frames.allocate().expect("no frame for the zero page");
    // SAFETY: a fresh frame, through the direct map just switched to.
    unsafe { phys_to_virt(zero).as_mut_ptr::<u8>().write_bytes(0, PAGE_SIZE as usize) };
    ZERO_FRAME.store(zero.as_u64(), Ordering::Relaxed);
```

A read fault in `fill` maps it read-only and not `OWNED`, and charges nothing:

`kernel/kernel64/src/process.rs:1094-1104`
```rust
    // A read of memory never written (K92): the shared zero page,
    // read-only, which costs no frame and is not charged. The first
    // write gives the page a frame of its own.
    if !write {
        let zero = flags.without(Flags::OWNED).without(Flags::WRITABLE);
        if tables.map(VirtAddr::new(page), mm::zero_frame(), PageSize::Size4K, zero, &mut mm::LockedFrames).is_err() {
            return Fault::NoMemory; // no frame left for a page table
        }
        mmu::commit_mappings();
        return Fault::Filled;
    }
```

The first write finds a page mapped read-only in writable memory and calls `written_at_last`, which puts a fresh zeroed, charged frame in its place. This was the first time a fault *replaced* a mapped frame rather than adding one, so it sets `shoot`: another thread may be reading the zero page there on another CPU, and the caller sends a shootdown once the locks are let go:

`kernel/kernel64/src/process.rs:1146-1162`
```rust
    if !process.account.charge(1) {
        return Fault::OverLimit(process.account.used(), process.account.limit());
    }
    let Some(frame) = mm::program_frame() else {
        process.account.uncharge(1);
        return Fault::NoMemory;
    };
    // SAFETY: a fresh frame, through the direct map. Zeroed, as the page
    // it takes the place of.
    unsafe { phys_to_virt(frame).as_mut_ptr::<u8>().write_bytes(0, PAGE_SIZE as usize) };
    tables.unmap(page_address);
    mmu::flush(page);
    let _ = tables.map(page_address, frame, PageSize::Size4K, flags, &mut mm::LockedFrames);
    mmu::commit_mappings();
    // Another CPU may still read the zero page there.
    *shoot = true;
    Fault::Filled
```

The rest follows from the flags. `mprotect` keeps a zero page read-only whatever the access, so a write still gets its frame (`process.rs:717-719`). `munmap` and `MADV_DONTNEED` take it out and free nothing (`unmap_range` skips it: "The zero page (K92) is nobody's to give back"). A kernel write into it (a `read()` into the buffer) goes through `fill` the same way. A read fault fills one zero page, which also keeps that 2 MiB window from becoming a big page later; a write fault may still make a big page.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Big pages | A read fault maps the 4 KiB zero page; a write fault may still make a big page | A read-only 2 MiB page of zeros: a second shared frame of 2 MiB, and a split on the first write (entry 273) |
| Where the write is seen | `fill`, for both the program's write and the kernel's | A pre-pass like copy-on-write's: would take the locks twice for every write a system call makes (entry 273) |
| Zero page for memory objects | Not done | Objects' frames are all made at once, before any read (entry 273, "not done") |

### See it work

`with programs pages` (`make pages64-test`) has entry 273's checks: 16 MiB read before written is zeros and costs page tables only; a write gives its page alone a frame and its neighbours still read zeros; a zero page made read-only refuses a write and made writable again takes one; `read()` into a zero page works and charges the frame; `munmap` gives back exactly the three written pages; a new mapping still reads zeros. Entry 273 reports `pages: 91 checks, all passed` on both CPUs at the time.

### Read more

- [273 The shared zero page, and a TLB that survives a switch](../docs/journal/273-memory-5.md)

---

## 16. Separate page tables for programs (speculation)

### The idea

Modern CPUs execute ahead speculatively and undo wrong guesses, but the undoing leaves traces in the caches that a program can time. **Meltdown** (2018) is the memory one: some CPUs read a kernel page for a user-mode instruction *before* checking that user mode may not, so any kernel page the program's tables map can be read through the cache side channel, whatever its flags say. Before 2018 every kernel mapped itself into every process's tables (it is faster: no table switch on a system call). The fix, called KPTI on Linux, is to give each process a second set of tables for user mode that maps almost none of the kernel: only the entry code and the few structures the CPU needs to get back into the kernel. Every entry switches to the full tables, every exit back.

### An analogy

A bank that used to let customers wait in the back office, trusting the "staff only" signs on the filing cabinets. After learning that customers could read the cabinets' labels through the glass, it gives customers a separate waiting room with only a counter and a door; staff walk them through the door when needed. The analogy stops at "walk": every system call now pays for the walk, about a microsecond here.

### How TheTaaJ does it

On the PC (K94, entry 274), each process may have a **shadow root**: a second top-level table with the same lower half as its real table (kept in step by `map`, section 3) and, above, a "kernel part" mapping only the entry code (a section of its own, `.text.user_entry`), the IDT, each CPU's GDT and TSS, each CPU's block (which holds the entry stack an interrupt from user mode arrives on), and each CPU's double-fault and NMI stacks:

`kernel/kernel64/src/paging.rs:778-791`
```rust
    /// Gives these tables a root for user mode (K94): the lower half as
    /// `root` has it, kept so; the upper half `kernel_part`'s - the few
    /// pages of the kernel a program's tables must still map. False if
    /// there was no frame for it.
    pub fn add_shadow(&mut self, kernel_part: &PageTables, frames: &mut impl FrameSource) -> bool {
        let Some(frame) = frames.allocate_frame() else { return false };
        let slots = self.format.kernel_slots();
        let shadow = self.table(frame);
        let source = self.table(self.root);
        shadow[..slots.start].copy_from_slice(&source[..slots.start]);
        shadow[slots.clone()].copy_from_slice(&kernel_part.table(kernel_part.root)[slots]);
        self.shadow = Some(frame);
        true
    }
```

The system-call entry loads the kernel's tables before touching anything of the kernel but the CPU's block; RSP is the only free register at that point:

`kernel/kernel64/src/arch/x86_64/syscall.rs:74-87`
```rust
    "syscall_entry:",
    // From the program's GS to this CPU's block. Interrupts are off
    // (FMASK), so nothing can come between this and the kernel stack.
    "    swapgs",
    "    mov gs:[{user_rsp}], rsp",
    // Separate tables (K94): the kernel's, before anything of the
    // kernel's but this CPU's block is touched. RSP is free until the
    // kernel stack is loaded.
    "    cmp qword ptr gs:[{split}], 0",
    "    je 1f",
    "    mov rsp, gs:[{kernel_cr3}]",
    "    mov cr3, rsp",
    "1:",
    "    mov rsp, gs:[{kernel_rsp}]",
```

Every return to a program by `iretq` goes through one routine, `return_to_user`, which loads the program's table last. The kernel's pages stop being global (a global page would stay in the TLB across the switch). With PCIDs, each process has two tags, its own for the kernel side and the same with bit 11 set for the user side (`USER_TAG`, `mmu.rs:298`); a flush under the kernel's tag marks the user tag stale, to be forgotten once on the way out.

It is switched on only where needed:

`kernel/kernel64/src/arch/x86_64/split.rs:82-92`
```rust
pub unsafe fn init() {
    let leaks = super::spec::found().meltdown;
    let forced = cfg!(feature = "separate-tables");
    if !leaks && !forced {
        kprintln!("[memory] separate tables for programs: not needed (the CPU does not leak kernel memory)");
        return;
    }
    // SAFETY: the direct map reaches every frame.
    let part = mm::with_frames(|frames| unsafe { PageTables::new(frames, mm::DIRECT_MAP) }).expect("no frame for the kernel part");
    *KERNEL_PART.lock() = Some(part);
    ON.store(true, Ordering::Relaxed);
```

"Leaks" means an Intel CPU without RDCL_NO, as Linux decides. QEMU's own PC model reports itself an Intel CPU with no IA32_ARCH_CAPABILITIES, so every default PC test runs with separate tables. On AArch64 the leak is reported (CSV3, and the Cortex-A75 is the only Arm design known to leak) but not mitigated. The same entry added the Spectre v2 and MDS mitigations (enhanced IBRS, IBPB between programs, `verw`), covered in [16-security](16-security.md).

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which CPUs | Intel without RDCL_NO, like Linux; forced by a feature for tests | Always: twice the CR3 loads on every system call, on CPUs that do not leak (entry 274) |
| The frame from user mode | The CPU pushes onto a per-CPU entry stack the program's tables map; the way in moves it to the thread's stack | Mapping every thread's kernel stack in every program's tables: they hold the kernel's data (entry 274) |
| The way out | One routine for every `iretq` to a program | The three copies there were: three places to get the switch right (entry 274) |
| AArch64 | Reported, not done | Trampoline vectors and a second TTBR1, for one Arm design QEMU cannot test (entry 274) |

### See it work

At boot on QEMU's default PC CPU: `[memory] separate tables for programs (K94): this CPU leaks kernel memory (Meltdown)`. With `make run64 TAAJ_CPU=max` on a host CPU that says RDCL_NO: `[memory] separate tables for programs: not needed (the CPU does not leak kernel memory)`. To force it on a CPU that does not leak:

```
make KERNEL64_FEATURES=separate-tables TAAJ_CPU=max boot64-test
```

Entry 274's cost, `ipcbench` medians of a 16-byte round trip with `-cpu max`: 2692 ns before, 4541 and 4075 ns with IBPB and separate tables forced; about 0.9 µs of that is separate tables (four ways in and out, each loading CR3, even with PCIDs).

### Read more

- [274 Speculation mitigations, and separate tables for programs](../docs/journal/274-memory-6.md)

---

## 17. ASLR: addresses at random

### The idea

An attacker who finds a way to write past a buffer still needs to know where things are: the stack, the heap, the code. If every run puts them at the same addresses, the attack can be written once. **Address space layout randomization** (ASLR) places them at random addresses chosen at each program start. It does not fix the bug; it turns a reliable exploit into a guess. Its strength is measured in places: how many different addresses each part can land at.

### An analogy

A hotel that gives each guest a random room number instead of always putting the first guest in room 101. A burglar who knows the routine can no longer walk straight to the right door. The analogy stops at the burglar's patience: with 16,384 possible stack places, one guess in 16,384 still succeeds, which is why ASLR is a layer, not a wall.

### How TheTaaJ does it

Entry 255 randomised two things per process (K25), from the kernel's random generator (`random::number`):

`kernel/kernel64/src/process.rs:2176-2190`
```rust
/// Where a new process's stack ends, and its mapping area searched
/// from a random base (K25). Page-aligned, as libc's `_start` relies on
/// when it works out the top from its own frame.
fn randomized_layout() -> (u64, Regions<Mapping>) {
    const STACK_PAGES: u64 = (64 << 20) / PAGE_SIZE; // 64 MiB, whatever the page size (K205)
    let quarter = (MAPPING_AREA.end - MAPPING_AREA.start) / 4 / PAGE_SIZE;
    let (a, b) = (crate::random::number(), crate::random::number());
    let stack_top = USER_STACK_TOP - (a % STACK_PAGES) * PAGE_SIZE;
    let mut mappings = Regions::new(MAPPING_AREA);
    if !aslr() {
        return (USER_STACK_TOP, mappings);
    }
    mappings.set_base(MAPPING_AREA.start + (b % quarter) * PAGE_SIZE);
    (stack_top, mappings)
}
```

- **The stack's top** is a random page up to 64 MiB under `abi::stack::TOP`: 16,384 places.
- **The mapping area** is searched from a random base in its first quarter (24 TiB, about 6 billion places). `Regions::allocate` takes the first room at or after the base, then wraps to the area's start (section 7). So the first `memory_reserve`, and with it `mmap` and `malloc`'s big blocks, lands somewhere new each run.

libc's `_start` had worked out the main stack from `abi::stack::TOP` for `pthread_getattr_np` (which Rust's std asks); it now notes an address in its own frame and rounds it up to a page.

**Since entry 255.** Entry 255 left programs' code and data at the fixed address they were linked for, and listed "a switch to turn ASLR off" as missing. Both exist now: position-independent programs (`image.movable`) are placed at a random multiple of their alignment in a 1 TiB `PROGRAM_AREA` above 4 GiB (2^28 places for 4 KiB alignment, `program_base`, `process.rs:1488-1500`), and the kernel's command line word `aslr=off` keeps everything where it was linked, for debugging. A relocatable *kernel* (K135) was not built in entry 255.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the stack moves | Down by a random page, up to 64 MiB, page-aligned | (Inferred from the code) unaligned offsets: libc's `_start` rounds its own frame up to the page to find the top |
| Where memory moves | A random base for the first-fit search, in the area's first quarter | (Inferred) a random address per mapping: the base keeps first fit and guard pages unchanged, and leaves three quarters of the area as room after it |
| A relocatable kernel in the same step | Not built | Done untested overnight, a mistake in any of three loaders is a machine that does not boot; left for a step of its own (entry 255) |

### See it work

Every boot, the self-test loads `hello` eight times and checks that every stack top and memory base is page-aligned and in range, and that there is more than one of each:

```
[selftest] aslr: one program loaded 8 times: 8 stack tops, 8 memory bases, N places for its code
```

(entry 255's line had only the first two counts; 7 is possible, rarely). `make boot64-test` runs it. The `memro` fault address in the boot log differs from run to run; entry 255 records that `aarch64-test` had to learn to read it from `memro`'s own line.

### Read more

- [255 ASLR: a program's stack and memory at random places](../docs/journal/255-boot-aslr.md)

---

## 18. Running out of memory

### The idea

With demand paging, memory runs out at a page fault, not at `malloc`. Three problems follow in any OS:

1. **The kernel's own allocations.** If programs' pages and the kernel's heap and page tables come from one pool, a program that touches page after page can leave the kernel nothing, and a kernel allocation that fails usually means a panic.
2. **Fairness.** One runaway program can take every frame, and the services fail with it. Systems answer with **per-process limits** (Unix `RLIMIT_AS`, Linux cgroups) and with **accounting**: every page and every kernel object counted against someone.
3. **Warning.** A program with a cache (a file system, a browser) could give memory back if told in time. Linux has pressure notifications (PSI); without one, the first sign is a failure.

And then the question nobody likes: when memory is gone, *which* program ends? Linux's **OOM killer** picks a victim by score.

### An analogy

A shared office budget. Each team has a spending limit (the account); the finance office keeps a reserve no team may touch, so it can always pay the electricity bill (the kernel's reserve); and when the account balance drops below a line, finance emails everyone "please spend less" before anything bounces (the pressure signal). The analogy stops at the victim: here nobody chooses which team to close; the one whose purchase bounced is the one stopped.

### How TheTaaJ does it

**Accounts** (entry 096, extended by entry 268). Each process has an `Account`, shared with the memory objects it makes. What is counted: the pages of a program's file, every reserved page as it is filled, and every memory object the program makes, for as long as the object lives wherever its handle went. Since K103, also channels, bytes of queued messages and processes started. Charging is lock-free, because a page fault on one CPU and a system call on another may charge one account at once:

`kernel/kernel64/src/account.rs:135-165`
```rust
    /// Takes `pages` more if they fit under the limit; false if not, and
    /// then nothing is taken.
    pub fn charge(&self, pages: u64) -> bool {
        let limit = self.limit.load(Ordering::Relaxed);
        self.used
            .try_update(Ordering::AcqRel, Ordering::Acquire, |used| {
                used.checked_add(pages).filter(|&total| total <= limit)
            })
            .is_ok()
    }

    /// Gives back `pages` taken earlier.
    pub fn uncharge(&self, pages: u64) {
        let before = self.used.fetch_sub(pages, Ordering::AcqRel);
        debug_assert!(before >= pages, "gave back more than was taken");
    }

    pub fn used(&self) -> u64 {
        self.used.load(Ordering::Acquire)
    }

    pub fn limit(&self) -> u64 {
        self.limit.load(Ordering::Acquire)
    }

    /// Lowers the limit to `pages`, if that is lower; returns the limit
    /// now. Pages already taken stay taken, even above it: only what is
    /// asked for next is refused.
    pub fn lower_limit(&self, pages: u64) -> u64 {
        self.limit.fetch_min(pages, Ordering::AcqRel).min(pages)
    }
```

Rust notes. `used.checked_add(pages).filter(|&total| total <= limit)` is the whole charge rule in one expression: overflow and the limit both give `None`, and `None` makes `try_update` refuse. `fetch_min` lowers atomically, so two lowerings at once can never raise the limit. For kernel objects a charge is a value, `Charge`, that gives itself back in its `Drop`: a message that is received, or a channel closed with messages in it, cannot forget to.

The **default limit** is the memory free at boot less a sixteenth, at least 16 MiB, that no single program can take (`account::default_limit`): 3836 MiB on a 4 GB PC, 476 MiB with 512 MB. `MEMORY_LIMIT` (call 32) only lowers; `getrlimit`/`setrlimit` with `RLIMIT_AS` or `RLIMIT_DATA` map to it, and raising is EPERM. A new program's limit is the lowest of the default, the loader's, and that of whoever made the memory object its file came in. The third matters because `posix_spawn` and the shell ask *init* to start programs; the asker read the file into an object of its own, which is counted against it and nobody else (`process.rs:1247-1255`).

**The kernel's reserve** (K85, entry 268). A 32nd of the memory free at boot, at least 1 MiB and at most 64 MiB, is the kernel's. Programs' frames stop short of it:

`kernel/kernel64/src/memory/frame.rs:341-354`
```rust
    /// Whether `count` more frames can be taken for a program without
    /// going into the kernel's reserve.
    pub fn program_can_take(&self, count: usize) -> bool {
        self.free >= self.reserve.saturating_add(count)
    }

    /// A frame for a program's page: as `allocate`, but None rather than
    /// a frame of the kernel's reserve.
    pub fn allocate_for_program(&mut self) -> Option<PhysAddr> {
        if !self.program_can_take(1) {
            return None;
        }
        self.allocate()
    }
```

And every system call that allocates in the kernel is refused at one gate, when half the reserve is gone, before it has taken anything:

`kernel/kernel64/src/syscall.rs:35-42`
```rust
    // A call that allocates in the kernel is refused here, before it has
    // taken anything, when the kernel's reserve is half gone (K85): one
    // let through finds what it needs in the other half, so no request
    // can run the kernel itself out of memory.
    let refused = allocates(number) && !crate::mm::kernel_room();
    let result = if refused {
        Err(Error::OutOfMemory)
    } else {
```

**Ending a program.** A program whose page fault finds no room is ended with the reason in the log:

`kernel/kernel64/src/process.rs:1308-1319`
```rust
pub fn out_of_memory(fault: Fault) -> ! {
    match fault {
        Fault::OverLimit(used, limit) => {
            let mib = |pages: u64| (pages * PAGE_SIZE) >> 20;
            end_current(
                abi::KILLED,
                format_args!("killed: out of memory - {} MiB used, its limit is {} MiB", mib(used), mib(limit)),
            )
        }
        _ => end_current(abi::KILLED, format_args!("killed: out of memory - the machine has none left")),
    }
}
```

Rust notes. The return type `!` ("never") says the function does not return: the current thread ends inside `end_current`.

**The pressure signal** (K86, `MEMORY_PRESSURE`, call 52). Any program may get a handle and wait on it with its other handles. It is ready while free frames are under twice the reserve, before calls are refused at half of it, and stays ready until there is room again. It turns ready as the frame that crosses the level is taken (`pressure::note`, K50), so a program that looks while it allocates is never too late. The boot CPU's timer tick looks too: it wakes the waiters when the signal has turned - not on every tick after - and it alone clears it:

`kernel/kernel64/src/pressure.rs:78-93`
```rust
pub fn check() {
    let turned_low = {
        let _looking = LOOKING.lock();
        let taken = PRETEND_TAKEN.load(Ordering::Relaxed);
        let now = crate::mm::with_frames(|frames| {
            let now = low(frames.free_frames().saturating_sub(taken), frames.reserve());
            LOW.store(now, Ordering::Relaxed);
            now
        });
        TOLD.swap(now, Ordering::Relaxed) != now && now
    };
    // Woken outside the lock: the waiters' queue has a lock of its own.
    if turned_low {
        WAITERS.wake_all();
    }
}
```

The levels, from entry 268:

```text
free frames
    |
    |  ....................  ready from here: give back a cache (K86)
 2R +-----------------------
    |  programs' pages stop at R; the kernel's own go on
  R +-----------------------
    |  ....................  calls that allocate refused (K85)
R/2 +-----------------------
    |  the kernel's last
  0 +-----------------------
```

For Rust programs it is `taaj::memory_pressure()`, for C `__taaj_memory_low(ms)`. Pages that can be given back when the signal is up are the subject of section 19.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where to stop programs | A reserve in the frame allocator | Fallible allocation on every kernel path alone: `Box::try_new` and `Arc::try_new` are unstable on the pinned Rust, and a kernel with no memory left cannot even end a program cleanly (entry 268) |
| Where to refuse calls | One list of calls that allocate, checked before dispatch, at half the reserve | `try_` on each path: many paths, each a chance to miss one (entry 268) |
| The reserve's size | A 32nd of free memory, 1 to 64 MiB | A fixed size: too much on a small machine, too little on a big one (entry 268) |
| The default limit | What was free at boot, less a sixteenth (16 MiB at least) | No limit unless asked: one runaway program takes every frame, and the services fail with it (entry 096) |
| Who a new program's limit comes from | The lowest of default, loader's, file object's maker's | A limit field in the spawn request: init would pass on whatever the asker claimed (entry 096) |
| What K103 counts | Channels, queued bytes, processes | Handles and threads: already bounded per process (entry 268) |
| The pressure level | Twice the reserve, one level | Several levels: no program yet would act on two (entry 268) |
| When pressure is looked at | Each time the allocator's lock is held for frames (one in 16 of a program's page faults), and the timer tick, which wakes the waiters | The tick alone: on a busy host it came so late that a program was ended before the signal was on (K50). Waking from the allocator: its callers hold locks that waking takes |
| Which program to stop | The one whose page fault found none | An OOM killer choosing a victim in the kernel: the item says that belongs to a user-space manager (entry 268) |

### See it work

At boot: `[memory] the kernel's reserve: 16384 frames (65536 KiB) programs cannot take` (entry 268, on a 4 GiB machine), and `[selftest] memory pressure: a waiter woken when memory ran low, and the signal gone when it came back` (the self-test pretends frames are gone rather than running the machine out).

`make bigmem64-test` and `make aarch64-bigmem-test` (4 GB, 4 CPUs):

- `with programs bigmem limit` lowers its limit to 64 MiB and starts another `bigmem`, which touches 256 MiB. The script requires `bigmem: limit lowered to 64 MiB, raising it refused`, `bigmem: my limit is 64 MiB`, and `"bigmem" killed: out of memory - 64 MiB used, its limit is 64 MiB`.
- `bigmem hold &` touches 2 GiB and waits on the pressure handle; `bigmem exhaust` touches all its limit allows. Entry 268 quotes:

```
bigmem: holding 2048 MiB
bigmem: exhaust: touching up to 3834 MiB
bigmem: hold: memory is running low - the signal came
bigmem: exhaust: memory low after 1907 MiB
[process] 58 "bigmem" killed: out of memory - the machine has none left
```

and the shell, the services and the steps after go on. Before K85 this was a kernel panic.

Host: the `account` tests (`charges_stop_at_the_limit` and the object counts) and `programs_stop_at_the_kernels_reserve` in `frame.rs`, in `make kernel64-test`.

### Read more

- [096 A bigger machine](../docs/journal/096-bigger-machine.md)
- [268 Memory: no panic for want of it, objects counted, and a signal before it runs out](../docs/journal/268-memory-1.md)

---

## 19. A generic pager, and pages given back

### The idea

Until now every page a program had was the kernel's to fill (zeros, or a copy) and the program's to keep. Nothing could be dropped when memory ran short. Classic kernels fix that with **paging**: some pages can always be had again (a file's clean pages can be re-read; a written page can be saved to swap), so under pressure the kernel **evicts** them and fetches them back on the next fault.

In a microkernel, the kernel does not know files or disks. Mach's answer was the **external pager**: a memory object whose pages are provided by a user-space program. On a fault the kernel sends the pager a request and the faulting thread waits; the pager replies with the page's bytes. Eviction is the reverse. The hard part is concurrency: a pager answering on one CPU, the kernel evicting the same page on a second, and a third thread touching it.

### An analogy

A library that keeps only part of its collection on the shelves and the rest in a warehouse run by another company. Ask for a book not on the shelf and the librarian phones the warehouse and you wait at the desk. When the shelves are full, the librarian sends some books back: unmarked ones are simply returned (the warehouse has its own copy), annotated ones are sent with a note to keep the annotations. The analogy stops at the waiting: here the thread waits inside a page fault, and the "book" is a 4 KiB page.

### How TheTaaJ does it

**Paged objects** (K88, entry 307). `memory_paged(size, channel, key, flags)` (call 65) makes an object with no pages. Its maker, the pager, holds the other end of `channel`. Each page is in one of four states:

`kernel/kernel64/src/memory_object.rs:46-57`
```rust
/// A page of a paged object (K88).
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    /// Not there; the pager not asked yet.
    Missing,
    /// Not there; the pager asked.
    Asked,
    /// There.
    Present(PhysAddr),
    /// Being taken out of every mapping and given back (K89, E5): wait.
    Evicting(PhysAddr),
}
```

A touch of a missing page faults. `paged_fault` looks under the object's page lock; if the page is there, it maps it there and then, so an eviction cannot start between the look and the mapping. If not, it asks the pager once (`FILL` with the key and offset) and waits:

`kernel/kernel64/src/process.rs:1282-1303`
```rust
        // Not there: the pager asked, and a wait until the page comes -
        // or an eviction ends, or the page goes missing again, when it
        // is asked for once more.
        match paged.ask(n) {
            Ok(()) => {}
            // Its channel full - of pages on their way to it, most often:
            // asked again in a moment, once the pager has read some.
            Err(Error::QueueFull) => {
                if !crate::threads::sleep(1) {
                    return Some(Fault::Filled); // a kill or a signal first
                }
                continue;
            }
            // No pager to ask: the touch is a fault.
            Err(_) => return Some(Fault::NotOurs),
        }
        use crate::memory_object::Page;
        if !paged.changed.wait_while(|| matches!(paged.page(n), Page::Asked | Page::Evicting(_))) {
            // A kill or a signal: the instruction runs again after it.
            return Some(Fault::Filled);
        }
    }
```

`memory_supply(object, offset, page)` (call 66) is the answer: the pager's page is copied into a fresh frame (charged to the object's maker), the state becomes `Present`, and every waiter is woken and maps it (`Paged::supply`, `memory_object.rs:103-140`). The kernel's own writes into a paged object's pages fetch them first, outside the locks, like COW pages.

**Pages given back** (K89). `reclaim.rs` runs where waiting for other CPUs is safe: on the way out of every system call, and before a pager's answer takes a frame. While free frames are under the swap level, it takes at most 64 pages at a time until it is 256 frames above it, clean pages first. The swap level is three times the kernel's reserve. Until swap-restart-1 it was the pressure level, twice the reserve. It was raised by the user's choice of 2026-12-24 ("hole B") so that a file service restarted while a program swaps has twice the reserve and 256 frames to start in. `kernel/kernel64/src/memory/reclaim_level.rs` has the arithmetic, the floor for small machines (4 MiB), and its host tests:

`kernel/kernel64/src/reclaim.rs:100-123`
```rust
fn reclaim(want: usize) {
    if RUNNING.swap(true, Ordering::Acquire) {
        return;
    }
    let objects: Vec<Arc<MemoryObject>> = PAGED.lock().iter().filter_map(Weak::upgrade).collect();
    let mut given = 0;
    for swap in [false, true] {
        for object in &objects {
            if given >= want {
                break;
            }
            let Some(paged) = object.pager() else { continue };
            // Clean: nothing maps it writable, so every page is as the
            // pager gave it. A swap object's pages are written: they go
            // to the pager first.
            if paged.swap != swap || (!swap && !object.writable_mapped_now_none()) {
                continue;
            }
            given += take_pages(object, want - given);
        }
    }
    RUNNING.store(false, Ordering::Release);
    say();
}
```

Each page is taken in steps no touch can get between:

`kernel/kernel64/src/reclaim.rs:131-155`
```rust
    for _ in 0..pages {
        if given >= want {
            break;
        }
        let n = paged.hand.fetch_add(1, Ordering::Relaxed) % pages;
        let Some(frame) = paged.begin_eviction(n) else { continue };
        for (process, start) in &mappings {
            process::unmap_paged(process, object, *start, n, frame);
        }
        // A swap page's bytes to its pager first; if its channel will
        // not take them, the page stays (and is mapped again when next
        // touched).
        if paged.swap && !paged.store(n, frame) {
            paged.end_eviction(n, true);
            break;
        }
        paged.end_eviction(n, false);
        free(object, frame);
        given += 1;
        if paged.swap {
            STORED.fetch_add(1, Ordering::Relaxed);
        } else {
            DROPPED.fetch_add(1, Ordering::Relaxed);
        }
    }
```

Marked `Evicting` (a touch now waits instead of asking), taken out of every mapping with every CPU told, the bytes sent to the pager for a swap page (`STORE`), then marked missing, the frame freed and the waiters woken. The pager's channel is in order, so it always receives a page's `STORE` before that page's next `FILL`. Which page: a **hand** per object that moves on from where the last eviction stopped (a clock without the accessed bits).

Rust notes. The list of paged objects holds **`Weak`** references: a pointer that does not keep its target alive. `Weak::upgrade` gives an `Arc` if the object still exists, `None` if it is gone, so a dead object is simply skipped. The object keeps the list of its mappings the same way, `Weak<Process>`, so a process that ended is passed over.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who fills a page | A program, the pager, through a channel | The kernel reading files: it knows memory objects, never files (entry 307) |
| A touch of a missing page | Waits in the fault, on the object's wait queue | Failing it with a signal for the program to retry: every program would need a handler (entry 307) |
| Mapping | What is there at once, the rest on first touch | All at once: a pager would have to fill everything first (entry 307) |
| What goes first | Clean pages, then swap pages | Swap first: writing costs more than asking again (entry 307) |
| Which page | The next after the last one taken (a hand) | Least recently used: the kernel would have to note every touch (accessed bits on two CPUs), for a first version that does not need it (entry 307) |
| Where reclaim runs | On the way out of system calls, and before a pager's answer takes a frame | In the fault or the allocator: both hold locks that unmapping everywhere would need (entry 307) |

### See it work

`make swap64-test` and `make aarch64-swap-test` boot a 192 MiB machine (up to about 4 minutes each; the script waits 240 s) and type `pagecheck`, then `swapcheck 160`. The script requires, for the pager:

```
pagecheck: 512 pages read: 512 asked of the pager, 0 more read again
pagecheck: memory short after N MiB taken; N pages given back meanwhile and asked of the pager again; every byte as the pager gave it
```

and from the kernel a line matching `[memory] memory short: N clean pages of paged objects given back, N sent to their pagers first (K89, E5)`. Entry 307's run printed `[memory] memory short: 512 clean pages of paged objects given back, 7778 sent to their pagers first (K89, E5)`.

### Read more

- [307 A generic pager, pages given back when memory is short, and swap](../docs/journal/307-memory-8.md)

---

## 20. Swap, and encrypted swap

### The idea

**Swap** is disk space that holds pages written by programs while their frames are used for something else. Under pressure the kernel writes a dirty page to swap and frees its frame; on the next touch it reads the page back. It turns "out of memory" into "slower". The danger is what goes to the disk: whatever a program had in memory (a passphrase as typed, a key, a document) stays on the disk after power-off, for whoever takes the disk. **Encrypted swap** encrypts each page with a key that exists only in memory for one boot; once the machine is off, the swap file is noise.

An **authenticated cipher** (AEAD, here ChaCha20-Poly1305) both encrypts and produces a **tag** that detects any change; a **nonce** is a number that must never be used twice with one key; **associated data** is extra input that is checked but not encrypted (here, where the page lives).

### An analogy

A warehouse for overflow furniture. Unencrypted swap stores your furniture in a unit anyone with bolt cutters can open after you leave. Encrypted swap ships it in sealed crates whose only key you carry in your pocket and throw away at the end of the day; the crate also has a tamper seal that names its shelf, so a crate moved to another shelf, or swapped with yesterday's, fails to open. The analogy stops at the key: there is no locksmith; a lost key means the furniture is gone, which for swap is exactly right.

### How TheTaaJ does it

**`swapd`** (E5, entry 307) is a service that answers on "swap". Asked for memory, it makes a paged object with the SWAP flag, itself the pager, and a `life` channel; when the asker closes it or ends, the memory and its stretch of the file are given back. `taaj::swap::Swap::new(size)` asks for it and maps it writable. The pages live in `/var/swap`, a stretch of the file per object, made fresh at each boot, at most 1 GiB, written through the file service. A `STORE` is gathered with the others waiting, and each run of pages side by side in the file is written in one request; a `FILL` first writes what is waiting, then reads its page back, or gives zeros for a page never stored.

Only memory asked of swapd swaps. Every program's own memory (malloc's reserved memory) does not: that is a later item (K208).

**Encryption** (K183, entry 313). Each page is sealed before it is written, with the audited crypto library:

`user/src/bin/swapd.rs:66-101`
```rust
/// The key the pages are sealed with (K183): made at boot, never
/// stored, wiped when swapd ends.
struct Sealer {
    key: [u8; 32],
    /// Pages sealed: each one's nonce, never used twice with this key.
    sealed: u64,
}

impl Sealer {
    fn new() -> Option<Sealer> {
        let mut key = [0u8; 32];
        taaj::random(&mut key).ok()?;
        Some(Sealer { key, sealed: 0 })
    }

    /// Encrypts `page`, to be written at `at` in the file: the seal to
    /// open it with.
    fn seal(&mut self, at: u64, page: &mut [u8]) -> Seal {
        let nonce = self.sealed;
        self.sealed += 1;
        let tag = Audited::chacha20poly1305_seal(&self.key, &nonce_bytes(nonce), &at.to_le_bytes(), page);
        Seal { nonce, tag }
    }

    /// Decrypts `page`, read from `at`: false - and `page` not to be
    /// used - if it is not what was sealed there.
    fn open(&self, at: u64, page: &mut [u8], seal: &Seal) -> bool {
        Audited::chacha20poly1305_open(&self.key, &nonce_bytes(seal.nonce), &at.to_le_bytes(), page, &seal.tag).is_ok()
    }
}

impl Drop for Sealer {
    fn drop(&mut self) {
        crypto::ct::wipe(&mut self.key);
    }
}
```

The nonce is a count of pages sealed, so it never repeats. The page's offset in the file is the associated data. Each page's nonce and tag (24 bytes) stay in swapd's memory, not in the file: a page changed, moved, or put back as an older copy fails its check, and swapd gives zeros and says so, as for a block a disk cannot read. No key, no swap: swapd says so and stops rather than write pages as they are. The `Drop` wipes the key with a constant-time wipe the compiler cannot optimise away.

**Discarded pages forgotten** (K291, k291-2). A swapped heap gives freed memory back with `MEMORY_DISCARD`, and the pages are zero at their next touch: the kernel never asks swapd for them again. So that swapd does not keep their copies (and write them, if they still wait), the kernel tells it with a `pager::FORGET` message: the first page's offset, then for each page side by side its STORE count when it was dropped, two bytes a page, at most 2048 pages a message (never bigger than a 4 KiB page's `STORE`). A run none of whose pages was ever stored is not sent, so a heap that never swapped sends nothing. swapd drops a copy only if it has read exactly that many `STORE`s of the page (`swapkeep::Counts::forget_wanted`): the `FORGET` is sent after the page was dropped, not under the lock that dropped it, so the page may have been written and stored again in between, that `STORE` ahead of the `FORGET` on the channel - then swapd has read one more, and keeps it. A full channel drops a `FORGET` rather than make the discard wait; the copy is then forgotten when the session ends. Its place in the file stays the object's either way: each object's stretch is its whole size. swapd says `[swapd] pages their programs discarded: N copies forgotten so far (K291)` at each new power of two.

The same change closed a race k291-1 had left: a discard makes a page the pager was asked for Fresh at once, and the pager's answer comes later. If by then the page had been written, stored and asked for again, that stale answer became the page. The kernel now counts the answers owed to such pages and passes them over in order (`Pages::stale_answer`), whatever the page is when they come.

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| A discarded page's copy at swapd | Forgotten at a kernel `FORGET`, in runs, with each page's STORE count | Kept until the object goes: written to the disk for nothing, and swapd's memory while writes fail. A `FORGET` without counts: it could drop a copy stored after the discard, and the page would come back as zeros. Sent again when the channel is full: the kernel would keep it for a pager that may never read (k291-2) |
| Swap for whom | Memory asked of swapd | Every program's own memory backed by swap: later work (K208) (entry 307) |
| The swap file | `/var/swap`, through the file service | A partition of its own: the file service already does the disk; a partition if speed calls for it (entry 307) |
| swapd's writes | Gathered, a run of pages a request | A page a request: each request is a commit, about 90 KB/s, 12,000 pages in nine minutes (entry 307) |
| Which library | The audited one (Monocypher) | Ours: real secrets wait until it takes over (entry 313) |
| Cipher | ChaCha20-Poly1305 | AES-GCM: without the CPU's AES instructions it is slower, and constant time only by masking (entry 313) |
| Where nonces and tags are kept | swapd's memory | In the file beside the page: a page and its tag could be put back together as they were (entry 313) |
| Associated data | The page's place in the file | None: a page could be moved to another place and still open (entry 313) |
| A page that fails its check | Zeros, and a line saying so | Stopping the program: a page that fails is a page lost, like a disk's unreadable block (entry 313) |

### See it work

At boot: `[swapd] ready: memory swapped to /var/swap, up to 1024 MiB, each page encrypted with a key made at boot`.

`make swap64-test` / `make aarch64-swap-test` (192 MiB machine) require:

```
swapcheck: 160 MiB of swap memory: 40960 pages written and read back in N ticks; every page as written
```

and then read `/var/swap` from the disk image on the host with `tfstool`: it must hold pages, and none of `swapcheck`'s markers as written (each page's marker ends in the bytes `WSPAWS`, and the count of those in the file must be 0). Entry 313: 40,939 pages in the file on x86_64 and 40,065 on AArch64, no markers. Typed by hand at the shell: `swapcheck 64` prints `64 MiB of swap memory: 16384 pages written and read back ...; every page as written` (entry 307's testing note).

### Read more

- [307 A generic pager, pages given back when memory is short, and swap](../docs/journal/307-memory-8.md)
- [313 Swap, encrypted](../docs/journal/313-crypto-2.md)

---

## 21. The page cache, shared with programs

### The idea

A **page cache** keeps file contents in memory so that every reader of a file shares one copy. In a monolithic kernel it is the kernel's, and `mmap` of a file maps its pages directly. Ten programs mapping one data file then hold one copy, not ten. TheTaaJ's kernel never sees files, so the cache must live in the file service, and the pages it shares must be ones nobody can change under the mappers: sealed memory objects.

### An analogy

A reference library that keeps one bound copy of each popular report and lends that same copy to everyone, read-only. If you want to scribble, you photocopy the page you scribble on (copy-on-write). When a new edition comes out, the library stops lending the old copy, but readers who already have it keep it. The analogy stops at "bound": the library keeps at most 16 MiB of such copies, and lets the least recently lent go first.

### How TheTaaJ does it

**MAP** (J79, entry 322) is a request to the file service (number 25 in `idl/files.idl`): some bytes of a file, from a page-aligned offset, at most 4 MiB. The answer is a **sealed** memory object holding those bytes (zeros past the file's end) and how many of its bytes are the file's. The handle may read, be duplicated and passed on; it cannot write, and no handle can (section 13).

The service keeps the copies it made in `MapCache`, and anyone asking for the same bytes of the same file, unchanged since, gets a handle to the one already there:

`fileserver/src/mapcache.rs:102-130`
```rust
    /// The copy of exactly these bytes, if one is kept: its object, and
    /// how many of its bytes are the file's.
    pub fn find(&mut self, key: &Key) -> Option<(H, u64)> {
        self.clock += 1;
        let clock = self.clock;
        let entry = self.entries.iter_mut().find(|entry| entry.key == *key)?;
        entry.used = clock;
        Some((entry.handle, entry.file_bytes))
    }

    /// Keeps `handle`, a copy of `key`'s bytes - `file_bytes` of them the
    /// file's. Returns the objects no longer kept, for the caller to let
    /// go: the least recently given, to make room; `handle` itself if it
    /// could never fit, or if a copy of the same bytes is kept already.
    #[must_use]
    pub fn insert(&mut self, key: Key, file_bytes: u64, handle: H) -> Vec<H> {
        if key.length > CACHE_MAX || self.entries.iter().any(|entry| entry.key == key) {
            return alloc::vec![handle];
        }
        let mut gone = Vec::new();
        while !self.entries.is_empty() && (self.entries.len() >= ENTRIES_MAX || self.bytes + key.length > CACHE_MAX) {
            let oldest = self.entries.iter().enumerate().min_by_key(|(_, entry)| entry.used).map_or(0, |(index, _)| index);
            gone.push(self.remove(oldest));
        }
        self.clock += 1;
        self.bytes += key.length;
        self.entries.push(Entry { key, file_bytes, handle, used: self.clock });
        gone
    }
```

Rust notes. `MapCache<H>` is **generic** over `H`, the type of a handle: on the machine a real kernel handle, in host tests any number. `#[must_use]` makes the compiler warn if a caller ignores the returned list; here, ignoring it would leak handles. The key is the path, the file's change stamp and size, the offset and the length.

Bounds: 16 MiB and 64 copies; the least recently given goes first; a copy that goes is only no longer given out, whoever has it keeps it. A copy goes stale at the first change that touches it: the service tells the cache of every change it makes, from the same list a file watch is told from (a write, truncation or removal; a rename from or onto the path; a removal or rename of a directory above). Files that are never kept: a file with two names (a write through the other name changes it with no change to this path), a removed file still open, and anything from a store someone else could change (FAT under `/mnt`, memory, `/dev`, `/proc` answer NotPermitted).

**Who pays.** Every memory object is counted against its maker, here the file service. To stop a program from making the service hold unbounded memory for it, the service makes a copy only while its own count stays within 32 MiB of what it held at the start and 16 MiB below its limit; past that it first lets go of every copy it keeps, and if still over, answers Busy and the program reads the file itself, as before. While the machine's memory is low (the pressure signal), the service keeps nothing.

**libc** (`mmap.c`, `__taaj_file_map`) asks for MAP first for every private mapping of a file, and maps the answer read-only, or copy-on-write if writable (section 14), so a written page becomes the writer's own:

`libc/c/mmap.c:175-184`
```c
    unsigned long long given, given_bytes;
    if (__taaj_file_map(fd, offset, rounded, &given, &given_bytes) == 0) {
        m.object = given;
        m.file_bytes = given_bytes;
        m.start = __taaj_object_map(m.object, writable);
        pthread_mutex_lock(&lock);
        if (m.start != NULL && remember_locked(&m) == 0) {
            pthread_mutex_unlock(&lock);
            return m.start;
        }
```

Entry 322 also fixed a bug from K201: a short mapping's copy held zeros after its length, and was given to a longer mapping of the same pages. A mapping now holds the file's bytes to the end of its last page, as on Unix. (The same entry's other half, J78, made the block cache hold writes and send them in runs, several requests in flight; that is a storage topic, in [10-storage-and-file-systems](10-storage-and-file-systems.md).)

### Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who makes the shared copy | The file service | The client making the object and the service filling and sealing it: the client could write between the fill and the seal, and the copy given to everyone would hold its bytes (entry 322) |
| Filled when | Whole, before the answer (a sealed object) | Page by page through the pager: the file can change while pages are still missing; an evicted clean page must be filled again with the *old* bytes; a pager that restarts leaves every mapping faulting. A later step, with versions of a file kept (entry 322) |
| When a copy goes stale | At every change to its path or a directory above, from the watches' list | By the change stamp alone: every change in one commit has one stamp, and a file renamed over another can share it and its size (entry 322) |
| Who pays | The service, within a budget; past it, the program | The first program to map it, as Linux's memory groups do: it would pay while others use it, and its limit would fail it for their mappings (entry 322) |
| How big | 4 MiB a request, 16 MiB kept | Bigger: the service reads it all before answering anyone else (entry 322) |

### See it work

Host, a few seconds each:

```
cd fileserver && cargo test
```

Entry 322 reports 76 `fileserver` tests, among them the MAP cache's (found, forgotten by each kind of change, least recently given first, what may be kept).

TheTaaJ: nothing new to type; every `mmap` of a file by a C program uses it. `make pages64-test` checks (entry 322): a mapping of a 256 KiB file cost the program 0 KiB; another program's mapping of the same bytes cost it 12 KiB (bookkeeping), with the file's bytes; after a change, a new mapping sees it and the old one does not; a copy-on-write page written is the writer's own; mappings of 100 and 200 bytes hold the file's bytes to the end of the page. The log lines:

```
pages: the file service's copy: the first mapping cost N KiB
pages: another program's mapping of the same bytes cost it N KiB; the file's bytes
```

### Read more

- [322 Several disk requests in flight, and a page cache shared with programs](../docs/journal/322-taajfs-10.md)
- [103 Memory for big programs, part 2](../docs/journal/103-shared-mappings.md) (where the design was first named)

---

## Summary

- RAM is handed out in 4 KiB frames by a **buddy allocator** (blocks of 1 to 1024 frames, a bitmap per order) that starts with every frame in use and frees only what the memory map calls usable, in two goes around the switch to the kernel's own tables. Each CPU keeps 16 frames for programs' page faults.
- **Page tables** are pure logic in `paging.rs`, one implementation for x86_64 and AArch64 through a `Format`, tested on the host with fake memory. The kernel maps all RAM at a **direct map**, maps itself W^X, and turns the low half off. AArch64's table switch follows **break before make**.
- **2 MiB pages** are used for programs' reserved memory (first write into an empty window), for memory objects, and for the direct map; any partial change **splits** them.
- The **kernel heap** is a first-fit free list (the `heap` crate, shared with programs), with per-CPU stacks of small blocks, and gives its tail back after system calls.
- A **memory object** is a list of frames reached through a handle, freed only when the last handle and the last mapping are gone; up to 4 GiB. The kernel picks mapping addresses and puts a guard page after each.
- Programs' memory is **reserved** and filled on first touch; reads of untouched memory map the **shared zero page**. `mprotect` and `MADV_DONTNEED` work on reservations; `PROT_NONE` keeps bytes by dropping `USER`. Kernel copies into user memory run with the process's locks held.
- **TLB**: x86 shootdowns go to the CPUs running the tables, page by page up to 32; PCIDs/ASIDs keep translations across switches, with a generation per address space.
- **Sealed** objects let programs share code and data pages with their file; data and private mappings are **copy-on-write**. `MAP_SHARED` writable mappings are copied and written back by libc. The file service hands out sealed copies as a **shared page cache**.
- **Separate tables** for programs on CPUs that leak (Meltdown). **ASLR** randomises the stack, the mapping base and position-independent programs.
- Running out never panics the kernel: a **reserve** programs cannot take, a gate that refuses allocating calls, **accounts** with limits, a **pressure signal**, and a clear "killed: out of memory" for the program whose fault found nothing.
- A **pager** protocol lets programs provide pages; under pressure the kernel gives back clean pages, then **swap** pages to `swapd`, which **encrypts** each with a per-boot key.

## Glossary

- **Access (TheTaaJ)**: what a page of a reservation allows: none, read, or read-write.
- **Account**: a process's count of pages and kernel objects it holds, and its limits; shared with the objects it makes.
- **Associated data**: input to an authenticated cipher that is checked but not encrypted; here a swap page's offset.
- **ASID**: AArch64's address-space identifier, a tag on TLB entries in TTBR0.
- **ASLR**: address space layout randomization; placing a program's parts at random addresses each run.
- **Big page / huge page / block**: a page-table entry above the last level that maps 2 MiB directly.
- **Break before make**: AArch64's rule that a translation must be removed (and forgotten) before a different one is installed.
- **Buddy allocator**: an allocator of power-of-two blocks that splits blocks to allocate and joins a block with its buddy when both are free.
- **Buddy**: the other half of the block twice a block's size; for block `i` at order `k`, block `i ^ 1`.
- **Commit (memory)**: giving a reserved page a real frame.
- **Copy-on-write (COW)**: sharing a page read-only and copying it at the first write.
- **CR3 / TTBR0 / TTBR1**: the registers holding the physical address of the top page table (x86; AArch64 low half; AArch64 high half).
- **Demand paging**: filling a page only when it is first touched, from a page fault.
- **Direct map**: all of physical memory mapped at one fixed virtual offset in the kernel.
- **DMA**: direct memory access; a device reading or writing memory by physical address.
- **Encrypted swap**: swap whose pages are encrypted with a key that exists only for one boot.
- **Eviction**: taking a page away from every mapping and freeing its frame, to be fetched again later.
- **Fragmentation**: free memory broken into pieces too small for the requests that come.
- **Frame**: a 4 KiB piece of physical RAM.
- **Frame allocator**: what hands out and takes back frames.
- **Free list**: a heap's list of free blocks, stored inside the free memory itself.
- **Guard page**: an unmapped page beside a stack or a mapping, so running past it faults.
- **Hand (reclaim)**: a per-object position from which eviction looks for the next page.
- **Heap**: an allocator of small blocks of any size, carved from bigger regions.
- **Memory map (firmware)**: the list of physical ranges and their kinds the firmware gives the kernel.
- **Memory object**: TheTaaJ's kernel object that is a list of frames, reached through a handle.
- **Memory pressure signal**: a handle that becomes ready when free memory falls under twice the kernel's reserve.
- **Meltdown**: a CPU flaw that lets user code read kernel memory mapped in its tables, through the cache.
- **MMU**: the memory management unit, the hardware that translates virtual addresses.
- **Nonce**: a number used once with a key in a cipher.
- **Order (buddy)**: the power of two of a block's size in frames.
- **OWNED (TheTaaJ flag)**: a page-table bit the CPU ignores, marking a frame that tearing down the address space frees.
- **Page**: a 4 KiB piece of an address space.
- **Page cache**: file contents kept in memory and shared by every reader and mapper.
- **Page fault**: the CPU's exception when an access finds no translation or not the right permission.
- **Page table**: one level of the tree that maps virtual pages to frames.
- **Paged object**: a memory object whose pages a user-space pager provides on first touch.
- **Pager**: the program that fills (and stores) a paged object's pages.
- **PCID**: x86's process-context identifier, a 12-bit tag on TLB entries in CR3.
- **Private mapping**: a mapping whose writes stay the writer's own (copy-on-write).
- **Reservation (reserved memory)**: address space recorded for a process with nothing mapped until touched.
- **Reserve (kernel's)**: frames programs cannot take, so the kernel's heap and tables always find some.
- **Sealing**: making a memory object read-only for good; no writable mapping can exist again.
- **Separate tables (KPTI)**: a second set of page tables for user mode that maps almost none of the kernel.
- **Shared zero page**: one frame of zeros mapped read-only wherever untouched memory is read.
- **Shootdown**: interrupting other CPUs so they forget translations that were removed.
- **Size class**: one of a few fixed sizes small requests are rounded to, each with its own free blocks.
- **Split (big page)**: replacing a 2 MiB entry with a table of 512 small entries mapping the same frames.
- **Swap**: disk space holding pages whose frames were reused, read back on the next touch.
- **Tag (TLB)**: a PCID or ASID; an address-space number attached to cached translations.
- **TLB**: translation lookaside buffer; the CPU's cache of recent translations.
- **Virtual address**: an address as code uses it, translated by the page tables.
- **W^X**: no page is both writable and executable, by anyone.
