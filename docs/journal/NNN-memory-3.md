# A buddy allocator, each CPU's own frames, and 2 MiB pages

*Journal entry #NNN · K90, K69 and K91, in one branch (`memory-3`), stacked on `memory-2`. Written on TheJat-WSL/ci. K69 is Era 13's; K90 and K91 are Era 16's.*

## Why

The frame allocator was one bitmap, a bit per 4 KiB frame, and one lock. That had three costs:

- **No big blocks.** Finding 512 frames together on a 2 MiB boundary meant scanning the bitmap for a free run. A 2 MiB page, DMA memory, anything contiguous was slow to find, or never found once memory was mixed up.
- **One lock for every CPU.** Every page fault of every program took the allocator's lock for its one frame. On two CPUs faulting at once, they took turns.
- **A TLB entry per 4 KiB.** A program touching 1 GiB took 262144 faults and as many TLB entries. Era 8's model weights are 1 to 3 GiB.

K90 makes big blocks cheap to find, K69 takes the lock off the fault path, and K91 uses the big blocks as big pages.

## What it is

### K90: a buddy allocator

- Frames are given in **blocks of 1 to 1024 frames** (orders 0 to 10), each on its own boundary.
- A block is found at once: each order has a bitmap of its free whole blocks, with a count and a hint where to look.
- A bigger block is split when no block of the order asked for is free. A freed block is joined with its buddy, again and again, while the buddy is free.
- The bit per frame is kept beside them, so everything that asked "is this frame used?" still asks it the same way.
- `allocate_block(order)` and `free_block` for callers that want a block. Contiguous runs (DMA) come from the smallest block that holds them; the tail is given back.
- Which block: the smallest order that has one, and the lowest block in it. Low memory is used first, as before, and big blocks stay whole as long as they can.

### K69: each CPU's own frames

- Each CPU keeps up to **16 frames for programs' pages**. A page fault takes one from its own CPU's store, under that CPU's lock only.
- When the store is empty, it is filled 16 at a time under one take of the allocator's lock.
- A page fault **zeroes its page outside every lock**. It takes the allocator's lock only when a new page table is needed.
- The cached frames are counted as unused: the memory report, `program_can_take` and K86's pressure see them as free.

### K91: 2 MiB pages for programs

- A page fault in a program's reserved memory fills the **whole 2 MiB window** with one big page from a buddy block, when:
  - the window is all inside the reservation;
  - the window is all one access (all read-write, say);
  - nothing in it is mapped yet;
  - the program's limit and the machine allow 512 pages more, and a 2 MiB block is free.
- Otherwise the fault fills one 4 KiB page, as before.
- `munmap` takes whole big pages out as they are. `munmap`, `madvise(DONTNEED)` and `mprotect` on part of a big page **split** it first into 512 small pages, and then act on the part.
- A big page's 512 frames are freed with the process's tables.

## How it works

The buddy allocator's map is per order: bit `i` of order `k` says block `i` (frames `i << k` to `(i + 1) << k`) is free and whole. A block is free in exactly one order. Allocating order `k`:

1. take the lowest set bit at the lowest order `j >= k` that has one;
2. clear it; while `j > k`, split: set the upper half's bit at order `j - 1` and keep the lower half;
3. mark the frames used in the per-frame bitmap.

Freeing is the reverse: while the buddy (`i ^ 1`) at this order is free, clear its bit and go one order up with the pair.

The per-CPU store is `CPU_CACHES[cpu]`, an `IrqLock` each: a fault never takes another CPU's lock. Lock order: a process's mappings, its tables, the CPU's store, the allocator. A TLB shootdown is still done with the process's locks released.

A big page is a level-2 leaf in the page tables (x86 PS bit, an AArch64 block). Splitting writes a new level-1 table of 512 entries with the same frames and flags and swaps it in. Its frames stay where they are, and each small page is OWNED.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| K90: the free lists | A bitmap per order, with a count and a hint | Linked lists through the free frames: they write into free memory, and a lookup by address (is my buddy free?) needs the bitmap anyway |
| K90: largest block | 4 MiB (order 10) | Bigger: nothing asks for more than 2 MiB yet, and a bigger top order splits more often |
| K69: what is cached | Frames for programs' pages, 16 a CPU | The kernel heap's own per-CPU caches, which K69 also names: the heap is not on the fault path. A new item, below |
| K91: when a big page | On the first fault in an empty 2 MiB window of a reservation, all one access | Big pages only on request (`MAP_HUGETLB`): programs would have to ask, and almost none would. Promoting 512 small pages later (as Linux's khugepaged does): a scanner, for memory that is mostly filled at once anyway |
| K91: a part of a big page changed | Split it into 512 small pages | Refuse the change: `mprotect` on one page of a heap must work |

## Bugs met

- **A double free in a host test.** Destroying the tables freed a 4 KiB page's frame rounded down to 2 MiB: I applied the big-page mask at every level. Only an owned level-2 leaf is 512 frames. The host test `big_pages_split_and_go` caught it before a boot did.
- **`aarch64-test` expected the wrong frame.** It checks that the highest free frame is reachable, and it named that frame: the one just below the crash record. It found one 48 frames lower. The free memory up to the crash record does not end on a 4 MiB boundary, so the buddy allocator holds its last few MiB as small blocks. It gives single frames from the smallest blocks first, so the boot's first page tables and stacks came from there. That is the allocator doing its job, keeping big blocks whole. The test now asks for the highest free frame in the top 4 MiB below the crash record. A second run then showed three more lines of the same kind: the disk's DMA memory, the kernel's own page tables and the paging test's pages were expected at `0x4...`, the lower half of the machine's 512 MiB. They now come from the top fragments too, at `0x5f...`. They passed the first run only because of timing. The patterns now take any address in the machine's memory.

## How I checked it

- **Host:** the kernel library's tests, the frame allocator's rewritten and new ones (a block and its buddy, splitting and joining, the tail of a run given back, every order full and emptied), the page tables' big pages split and destroyed on both arches, `Protections::uniform`: 273 pass.
- **The boot's selftest**: `[selftest] frames: allocate, free, a 2 MiB block and back; the kernel's own are not free`.
- **`pages.c`** (`pages64-test`, `aarch64-pages-test`): an `mprotect` of one page inside a big page makes that page read-only and leaves its neighbours writable.
- **`bigmem.c`** gained `faults`: 4 threads each touch 256 MiB at once, timed. `bigmem64-test` runs it, and its 3 GiB touch was timed already.
- **Measured** with `bigmem64-test`, twice at each step (KVM, 4 CPUs, 4 GiB). Each step is one commit of the branch, with `bigmem.c`'s new `faults` mode given to the step before K90 too:

  | Step | 3 GiB touched by one thread | 4 threads, 256 MiB each at once |
  |---|---|---|
  | Before (`memory-2`) | 2.1 s, 1.4 s | 1268, 1125 faults a ms |
  | K90, the buddy allocator | 1.7 s, 1.8 s | 1162, 1102 |
  | K69, each CPU's frames | 1.8 s, 1.3 s | 1225, 1291 |
  | K91, 2 MiB pages | 2.7 s, 1.4 s | 2293, 2568 (4 KiB pages' worth) |

  K90 costs nothing measurable, which is what it had to show: it is for big blocks, not for speed. K69 shows no clear gain on 4 emulated CPUs. A fault's time here is mostly the exit to the host and zeroing the page, not the lock. K91 roughly doubles the rate: one fault, and one zeroing of 2 MiB, does what 512 did. The one-thread 3 GiB times swing between runs (1.3 to 2.7 s) at every step. The slow K91 run was taken while a second tree was building, so they show no difference either way.

- **Boot tests by hand, all passed** (in parallel, two trees at once): `boot64-test`, `smp64-test`, `kill64-test`, `debug64-test`, `fuzz64-test`, `aarch64-fuzz-test`, `pages64-test`, `aarch64-pages-test` (81 checks), `bigmem64-test` and `aarch64-bigmem-test` (the 4 threads at 2717 faults a millisecond on that run), and `aarch64-test` after its fix.
- The full `make test64` is for the night.

## Not done

- **The kernel heap's per-CPU caches** (the other half of K69's row). A new item, K?-heapcache, in the `memory` lane.
- **2 MiB pages for the kernel's own memory**, and for memory objects (K93's, the next branch).
- **Promoting** a window already filled with small pages to a big page.

## What I learned

The three were one piece of work. Without the buddy allocator, a 2 MiB page has nowhere to come from. Without big pages, the buddy allocator's blocks have few users. The per-CPU store is what makes the small faults that are left cheap.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| (the boot) | `[selftest] frames: allocate, free, a 2 MiB block and back; the kernel's own are not free` |
| `with programs pages` | `pages: N checks, all passed` |

Host checks: `cd kernel/kernel64 && cargo test --lib`.

Automated: `make bigmem64-test`, `make test64`.
