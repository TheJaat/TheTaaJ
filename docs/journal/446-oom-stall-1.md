# K?-oom-stall: one `mmap(PROT_NONE)` of 64 GiB walked 16M pages with interrupts off

*Journal entry #446 · MaK-WSL/boot (Track D) for the sched lane, 2026-12-10. K?-oom-stall was found by `blk-stall-2`: CPU 0 went seconds without a tick while libc-test's four memory tests ran. This entry finds why by reading the code, measures it on the host, and fixes it. Boot tests: for the night.*

## The cause

The four tests (`malloc-oom`, `malloc-brk-fail`, `pthread_create-oom`, `setenv-oom`) begin with libc-test's `t_vmfill`/`t_memfill`. These fill the address space with anonymous `PROT_NONE` mappings, finding the largest that still fits by binary search: dozens of `mmap` and `munmap` calls of up to `RESERVE_MAX` (64 GiB) each. They touch nothing.

Our libc's `mmap(PROT_NONE)` is `MEMORY_RESERVE` followed by `MEMORY_PROTECT` over the whole range (`libc/c/mmap.c`). In the kernel (`process.rs`):
- **`protect_memory`** walked the range **page by page**: `tables.unmap` for each 4 KiB page, 16,777,216 walks for 64 GiB. It did this inside the process's tables lock **and** inside `mm::with_frames` - both `IrqLock`s. So interrupts were off on that CPU for the whole walk, and every other CPU that needed a frame (any page fault) spun on the global frame lock.
- **`unmap_range`** (for `munmap` and `MEMORY_DISCARD`) walked the same way, under the tables lock.
- **`split_big`** visited every 2 MiB window (32768 for 64 GiB), and `unmap_memory`'s private-mapping loop every page.

When the program ran on CPU 0, CPU 0 took no tick; on another CPU, CPU 0 could still spin on the frame lock. init's watchdog, counting the host's seconds, then stopped `blk` and the other services.

**It is also a security bug:** any program, with no privilege, could stop every CPU for seconds with one `mmap(64 GiB, PROT_NONE)`, again and again.

**TCG's broadcast TLB flushes are not the cause here.** `mmu::flush` (`tlbi vaae1is`) is issued only for pages that were mapped, and these ranges have none. AArch64's `tlb::shootdown` is empty; x86's reloads CR3 past `PAGE_BY_PAGE` pages. Checked by reading `tlb.rs`; nothing to count.

## Measured on the host

`paging.rs`'s new ignored test `walk_cost_of_an_empty_64_gib`: an address space with one page mapped, then the 64 GiB `64 GiB..128 GiB` walked both ways.

| Build | Page by page (old) | Skipping (new) |
|---|---|---|
| debug | 16,777,216 walks in 1.18 s | 1 look in 7.5 µs |
| release (the kernel's) | 16,777,216 walks in 69.7 ms | 1 look in 1.1 µs |

70 ms natively per call. If TCG runs kernel code like this some 10-50 times slower (an estimate, not measured here), that is 0.7-3.5 s per call. That is the size of the gaps seen (1-5.6 s, entry `blk-stall-2`). Under KVM it is close to native: x86's gaps in the same tests were mostly 250 ms to 1 s.

```
cd kernel/kernel64 && cargo test --release --lib --target x86_64-unknown-linux-gnu walk_cost -- --ignored --nocapture
```

## The fix (TheKernel `oom-stall-1`)

- **`PageTables::next_present(virt, end)`** (`paging.rs`): the first page at or after `virt` that may be mapped. It skips an absent entry whole at every level: an empty 512 GiB in one step. A walk now costs what is mapped in the range, not how wide the range is.
- **`process.rs`:** `protect_memory`, `unmap_range` (so `munmap` and `MEMORY_DISCARD`), `split_big` and `unmap_memory`'s private-mapping loop all go through `next_page`, built on it.
- **`protect_memory` no longer holds the frame allocator's lock.** It takes no frame: the tables of a page that was mapped are there. `mm::LockedFrames` is passed instead, which would lock only if a frame were asked for.
- **Work per lock hold** is now bounded by the pages mapped in the range. Those are bounded by the program's memory, which it has paid for. The tables lock is not yet given up part-way through a large touched range. Not needed for this bug; noted below.
- **Track A:** no scheduler-visible lock changes. These are the process's tables lock and the frame lock, which the scheduler never takes.

## How it was checked

- **New host tests (`paging.rs`):** `skipping_finds_what_page_by_page_finds_x86` and `_in_every_shape` (AArch64, x86 with five levels, Sv48, Sv57).
  - The range is 1 GiB across a 512 GiB line. Pages are placed at its first and last page, either side of the line, one alone, 600 in a row across a 2 MiB line, and one 2 MiB page.
  - Skipping finds exactly the pages that page by page finds: 1117 pages.
  - It asks fewer than 4196 times where page by page asks 262,144 times.
  - An empty 64 GiB costs one look.
- **`skipping_stops_at_the_top_of_the_address_space`:** no overflow at the last page.
- **`cargo test --lib` (host):** 336 passed.
- **`cargo check --release`** for x86_64 and `aarch64-unknown-none-softfloat`: clean.
- **Not host-tested:** `process.rs`'s callers (the kernel binary has no host tests). The night's boots test them.

## Bugs

**1. One `mmap(PROT_NONE)` froze the machine for seconds** (above).
- Evidence: `blk-stall-2`'s counts (536 of 537 long gaps in the memory tests), and the host measurement.
- Cause: page-by-page walks of untouched ranges under `IrqLock`s, one with the global frame lock.
- Fix: `next_present` and the frame lock dropped from `protect_memory`.
- Proof: the host tests above; the night experiment below.

## The night experiment (the proof)

Boot tests: for the night:
- `aarch64-conformance-test` and `conformance64-test`;
- `aarch64-pages-test` and `pages64-test` (K91's big pages: `split_big`, `unmap_range`);
- `protect64-test` (mprotect);
- `aarch64-bigmem-test` and `bigmem64-test`;
- `fault64-test`;
- `stall64-test` and `aarch64-stall-test`.

Then main against this branch, `aarch64-conformance-test` alone under the test64 lock, 3 runs each. In each run, count `[clock] CPU 0 had no tick` lines of 1 s or more while the four memory tests run, and any `has not answered`. Expected: main as in `blk-stall-2` (up to 53 a boot); the branch 0. `tools/stall-scan.py` reads the kept logs.

## What is still missing

- **A large *touched* range is still walked in one hold.** `munmap` of 1.5 GiB that was all touched still walks 393,216 pages with interrupts off. That is bounded by memory the program pays for, but it can be long under emulation. Giving up the tables lock part-way through is not enough:
  - the process's `mappings` is an `IrqLock` too, held across the whole call, so interrupts stay off anyway;
  - letting it go early is not safe. Once `unmap_memory` has removed the mapping, another thread may get the same addresses from a new `mmap` and fault pages in, which the rest of the walk would then take and free.
  - It needs the address range held back until the walk is done, or `mappings` made a lock that sleeps rather than spins with interrupts off. That is a design change, for its own item (K?-long-unmap), not this fix.
- **init's watchdog counts the host's time** (entry 285): a machine the host does not run cannot answer.

## Testing note

`tools/stall-scan.py --since YYYYMMDD` after the night test. A long gap during the memory tests on this branch is a regression of this fix. The host measurement: the command above.
