# malloc-large-1: why Mesa's context costs five times Linux's - not malloc's list; calloc no longer writes memory that is zero already

## Why

mesa-2 measured Mesa's OSMesa context at 74-81 ms on TheTaaJ (KVM) against ~14.5 ms on Linux with the same Mesa, a second context as slow, and guessed the cause: libc's malloc keeps blocks over 8 KiB on the heap's first-fit list, O(n) a call (mesa-2's "What is next", 2). This step measured before changing anything. The list is not the cause. calloc did waste work - it wrote every byte of every block, faulting in pages the program never uses - and that is fixed here. But the context's time on TheTaaJ goes to first touches of memory in the kernel: big pages filled whole where Mesa touches a quarter of them, and a 4 KiB page fault that costs five times Linux's. Those are the kernel's (What is next).

## Measured: where a context's time goes

### On Linux: what a context allocates

A shim (`LD_PRELOAD`, in the scratchpad, not committed) logged every malloc, calloc, realloc, free and memalign of the host's `build/mesa/host/osmesa-test`, with markers at osmesa-test's clock reads, so the two context creations could be cut out of the trace. Each creation, the first and the second alike:

| calls | count |
|---|---|
| calloc | 19,060 |
| malloc | ~700 |
| realloc | 1,155 |
| free | ~1,190 |
| posix_memalign/aligned_alloc | 63 |
| **blocks over 8 KiB** (the list's) | **930**: 768 of 262,368 bytes, 129 of 145,936, 9 of 65,536, a few others |
| bytes calloc'd | **221.5 MB** |

The 768 blocks of 256 KiB are softpipe's texture tile caches: one per shader stage (6) and sampler view (128), each 16 tiles of 16 KiB, calloc'd (`sp_create_tex_tile_cache`), which then marks each tile invalid - one write every 16 KiB. So a context callocs 200 MB and touches about 18 of each cache's 64 pages. glibc spends about 2 ms of the 14.5 in all those calls (the shim's cycle counts).

### Replayed against TheTaaJ's allocator, on the host

The trace replayed (a Rust program over the `heap` crate, in the scratchpad: its list, its pieces, regions grown as user/src/allocator.rs grows them, MADV_DONTNEED where TheTaaJ discards), counting what each large allocation costs. The program's own writes are not replayed - only the allocator's work:

| | a context's time | page faults | list steps (930 large allocations) | bytes calloc wrote |
|---|---|---|---|---|
| before | 60-89 ms | 54,800 | 10,200-22,000 (11-24 each) | 211 MB |
| after (this step) | 2.6 ms | 1,900 | the same | 1 MB |

The list walk is 11-24 free blocks per large allocation: nothing. The time is calloc writing 211 MB, each page faulted in first.

### On TheTaaJ: what a page's first touch costs

Small C programs (scratchpad, not committed) booted one at a time through `ports/mesa/mesa-test.sh` (its checks fail - it is not osmesa-test - but the log holds their lines), KVM, `-smp 2`, MaK-WSL (KVM nested in WSL2):

| | TheTaaJ | Linux (the host) |
|---|---|---|
| a 4 KiB page's first touch (16,384 in 1 MiB reservations; again after a discard) | **3.7 µs** (60-62 ms), the same each round | 0.76 µs |
| a 2 MiB big page's first touch (K91: a window wholly in a reservation) | **1,066 µs** in frames the VM had never used, 440-451 µs after | - |
| writing 120 MiB already mapped | 20-24 ms | - |

A Mesa-like loop (768 callocs of 262,368 bytes, then the 17 writes softpipe makes in each; freed between the rows), the same boot:

| | TheTaaJ | Linux |
|---|---|---|
| calloc (this step), the heap growing | 168 ms | 17 ms |
| calloc (this step), on freed memory | 84 ms | 47 ms |
| malloc + memset (calloc before this step), on freed memory | 360 ms | 76 ms |
| malloc + memset (calloc before this step), the heap growing | 370 ms | 80 ms |

(That boot was slow throughout - other trees' builds beside it; the rows are its own comparison.)

### What a Mesa context does on TheTaaJ, after this step

osmesa-test was given two temporary lines (`__taaj_memory_used` around each creation; not committed) and booted with this step's libc: **the first creation charged 195,372 KiB, the second 202,752 KiB**, the heap all reserved regions (10, no swap pieces). calloc writes nothing of those blocks now, so the 200 MB is the kernel's: the heap's regions are reserved memory, every 2 MiB window wholly inside one is filled with a big page at its first touch (K91), and malloc's header at the start of each 256 KiB cache, and softpipe's first write into it, are such first touches. About 100 windows, 440-1,066 µs each: **44-107 ms, the whole difference from Linux**. Linux gives these blocks fresh mmap'd 4 KiB pages and faults in only the ~18 touched (its whole run: 28,341 faults, 120 MB at most resident).

Nor would 4 KiB pages make TheTaaJ Linux's equal: ~13,800 touched pages at 3.7 µs is 51 ms. Both are in the kernel's memory code (TheJat-WSL's `memory` lane): What is next, 1-2.

osmesa-test's own line, `mesa64-test` under KVM:

| | context | created | a second created | first frame | a frame |
|---|---|---|---|---|---|
| before (this tree, main and mesa-2 merged) | 80,043 | 80,027 | 74,149 | 1,328 | 40 |
| after, calloc's pages discarded only (the first try, Design) | 85,369 | 85,353 | 104,512 | 1,984 | 64 |
| after (this step) | 78,726 | 78,710 | 73,931 | 1,258 | 37 |
| after (this step), the final boot (a loaded machine: a frame 96 µs, not 37) | 106,091 | 106,068 | 98,422 | 2,667 | 96 |

So Mesa's context is not faster: its 200 MB are filled by the kernel's big pages whatever calloc does. What changed is everything else that callocs big blocks and does not use all of them (the table above: 2-4x), and that a calloc'd page no longer counts against the program until it is touched - where the kernel gives 4 KiB pages (swap pieces, which every program started with "swap" gets, small reservations).

## Design

calloc of a big block (one of the heap's list: over 8 KiB with its header) now asks the heap for zeroed memory - `alloc_zeroed`, Rust's own hook, so `vec![0; n]` in a Rust program gets the same - and the heap writes only what may not be zero:

- **Fresh memory is not written** (`heap::fresh`). Each region the heap is given has a mark: from it to the region's end, nothing has ever been handed out, so it is zero as the kernel gave it. Every block the list hands out raises its region's mark past it (one lookup, newest region first, and a store). A block starting at or above the mark is zero but for its first 16 bytes, which may hold the free block header the heap wrote at the mark - those are written. Why only those: the heap writes a free block's header at a region's start (the first mark), at the end of a block it cuts (which becomes the mark), and at the start of blocks handed out or free blocks below the mark - never above it. The property is tested with the real `Heap` over zeroed memory, the "program" writing every byte it is given (Tests).
- **A big block that is not fresh has the kernel zero its whole pages** (`heap::zero`, at 64 KiB or more): MEMORY_DISCARD over the pages wholly inside the block - each is zero at its next touch, and costs nothing until then - and only the bytes either side written. A block freed with a free of 64 KiB or more had its pages given back already (entry 102), so writing it would fault them in to zero them a second time. If the discard is refused (a swap piece made without ZERO, on an old kernel), the pages are written as before.
- Smaller blocks are written, as before: one system call costs more than writing a few pages.
- Small blocks (8 KiB or less, the pieces' size classes) are written, as before; and with TAAJ_MALLOC_CHECK=1 nothing changes but that calloc's block is no longer filled with 0xaa first.

The list itself is unchanged: first fit, O(n) - measured short (11-24 steps) for this workload, and the pieces (J88, j115-11) already take the many small blocks off it.

**The first try** was the discard alone, for every calloc of 64 KiB or more: the same Mesa time (85 ms), since the regions were fresh and big-paged anyway - a discard of a big page already filled splits it. The mark makes the fresh case cost nothing.

**Worst cases.**
- A calloc of 64 KiB or more, not fresh, on memory still mapped (freed in pieces under 64 KiB, so never given back), that the program then writes whole: the discard costs about what writing would (768 x 63 pages: 45 ms against 46 ms), and every page is faulted in again as it is written (3.7 µs each here) - up to about 5x that calloc's cost before. glibc's mmap'd callocs pay the same faults.
- A discard in a big page splits it into 4 KiB pages (K91).
- More than 128 regions (`fresh::REGIONS`): the later ones are never fresh - written by hand, as before. A heap's regions double from 1 MiB, or are 64 MiB swap pieces: 128 is past 4 GiB.
- Memory: the mark is 24 bytes a region (3 KiB in all); no change to blocks, headers or fragmentation.
- Threads: the mark is under the heap's lock, like the list; the zeroing is done after the lock is let go, on the caller's own block.

## Bugs

### 1. calloc faulted in, charged and wrote every page of a big block

- **Evidence**: the Mesa-like loop on TheTaaJ - 768 callocs of 262,368 bytes, 17 writes in each: 360-370 ms written whole, against 84-168 ms now (the same boot). The host replay of Mesa's trace: 211 MB written, 54,800 page faults per context.
- **Cause**: `calloc` was `malloc` and `write_bytes(0)` over the whole block (libc/src/memory.rs). Memory the heap had never handed out is zero already; and a block freed with a free of 64 KiB or more had its pages given back to the kernel, so writing it faulted each page in to zero it twice.
- **Fix**: calloc asks the heap for zeroed memory; the heap writes nothing that is fresh (`heap::fresh`) and has the kernel zero a big block's pages elsewhere (`heap::zero`); user/src/allocator.rs's `alloc_zeroed`.
- **Proof**: the table above; the host tests (`fresh::tests::a_fresh_block_is_zero`, `zero_writes_the_block_and_nothing_else`); cmem's new checks in `boot64-test` (Tests).

## Tests

Only what was run, on MaK-WSL, 2026-12-24/25; builds under `systemd-run ... CPUQuota=400% ... nice -n 15`, boots one at a time under `flock /tmp/taaj-test64.lock nice -n 19`:

- **`cd heap && cargo test`: 27 passed**, four of them new: `the_pages_wholly_inside_a_block`, `zero_writes_the_block_and_nothing_else` (4,000 random places and lengths in memory full of 0x5a, discard working and refused: the block all zero, every byte around it unchanged, every page handed to discard wholly inside), `a_fresh_block_is_zero` (20,000 random allocations and frees, alignments 16 to 4 KiB, two regions, every byte handed out written by the "program": each block called fresh checked zero past its first 16 bytes - 5 MB checked), `the_mark_rises_and_unknown_regions_are_never_fresh`.
- **Hand mutations, each caught** (then put back): in `zero`, the last edge one byte longer (writes past the block), the first edge one byte short, the refused discard not written, `pages_inside` rounding the end up; in `Fresh::take`, the mark raised to the block's start instead of its end, the header not excepted (HEADER 0). Two survived the first tests - fresh 16 bytes below the mark, and a region matched by its end alone (an older region below a newer one) - and the second test was given an assertion for each; both caught since.
- **cmem's new checks**, first on the host under glibc with ASan and UBSan (LLVM 18.1.3's clang, `-O1 -fsanitize=address,undefined`): `calloc_at_random` - 1,500 rounds over 48 slots of malloc, calloc, posix_memalign (16 to 4 KiB) and realloc, 1 byte to 300 KB, each block filled with its own byte and checked whole at realloc and free, each calloc checked zero - returns 1; two hand mutations (a calloc'd byte left non-zero, a realloc'd block's last byte changed) each return 0.
- **`make libc-test`: passed.**
- **The host replay** of Mesa's trace (the table in Measured).
- **`make mesa64-test`, three boots under KVM, all passed** with the host's hash (a8574d7c2aa91e15): before (this tree before the change), context 80,043 us; after, 78,726 us; the final tree (comments only changed since), 106,091 us on a machine busy with other trees' work (a frame 96 µs against 37).
- **`make boot64-test`: passed**, cmem saying `memory: 23 checks, all passed` (the three new checks among them) in `build/serial64.log`.
- **`make aarch64-test`: passed** (`aarch64-test: all passed`), emulated - the Rust programs' heap with `alloc_zeroed`.
- **`make aarch64-keys-test`: passed**, cmem on AArch64 saying `memory: 23 checks, all passed` (`build/aarch64/keys.log`).
- Not run: `make test64`, `tcc64-test`, the other boots; `cargo +nightly miri` (not installed here).

## What is next

1. **Big pages where a program touches little** (the kernel, TheJat-WSL's `memory` lane): a heap region's 2 MiB windows are filled whole at their first touch (K91), so a program that callocs much and touches a quarter of it - Mesa's 200 MB of texture caches per context - is zeroed and charged for all of it: 44-107 ms and 200 MB per context. Linux's choice (THP `madvise`) is no big pages for a heap unless asked. A big page at the second touch in a window, or for windows a program asked for (MEMORY_RESERVE's flag), would keep K91's gain for programs that use their memory.
2. **A 4 KiB page fault at 3.7 µs** against Linux's 0.76 µs on the same machine (KVM nested in WSL2: measured here, to be measured on a plain host and a real PC): where it goes (entry and exit, the locks, `user_page_added`), with K212's spawn measurements.
3. Then Mesa's context again (mesa64-test's times line).

## The goals

- Fast: a big calloc costs what the program touches, not what it asked for; the list was measured, not rewritten on a guess.
- Reliable: the fresh rule is proved against the real heap with every byte checked, and a refused discard falls back to writing.
- Lean: a calloc'd page no longer counts against the program before it is touched (where the kernel gives 4 KiB pages).

## Testing note

```
cd heap && cargo test
make libc-test
make boot64-test
make mesa64-test
```

`cargo test` ends `27 passed`; `boot64-test` passes with `memory: 23 checks, all passed` from cmem (three new: a big calloc where memory was used, the blocks beside it, and blocks at random); `mesa64-test` passes with its times line (the context is still ~75-80 ms under KVM: What is next, 1-2).
