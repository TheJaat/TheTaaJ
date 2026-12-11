# K?-long-unmap: `munmap` gives up its locks between chunks, its addresses held back meanwhile

*Journal entry #NNN · MaK-WSL/boot (Track D) for the sched lane, 2026-12-10. On `oom-stall-1`, which made walks skip what has no tables. What that left: a range that was all touched is still walked in one hold of two `IrqLock`s. Development only (no boots tonight, the user's word); boot tests listed for when they run again.*

## The problem

`unmap_memory` (`munmap`) held the process's `mappings` lock and its tables lock - both `IrqLock`s, interrupts off - from the first page to the last. After `oom-stall-1` the walk costs what is mapped, but a range all touched is still big: 1.5 GiB is 393,216 pages, each a table walk and a TLB flush, in one hold.

Letting the locks go part-way was not safe while the mapping was **removed** from `mappings` first: another thread's `mmap` could be given the same addresses, fault pages in, and the walk still going would take those pages and free their frames - another mapping's memory freed under it.

## The design (the coordinator's suggestion, as built)

1. **Mark, don't remove.** Under the `mappings` lock the region's value becomes `Mapping::Leaving` (a new variant), in place; what it was is kept for the walk. `allocate` never gives out a recorded region's addresses, so nothing new lands there. A touch there is a fault (`fill` knows only `Reserved`), as after the unmap; a second `munmap` of it, or `mprotect`/`MADV_DONTNEED` on it, is refused.
2. **Walk in chunks.** `in_chunks` takes the tables lock, handles up to `CHUNK` = 512 pages that may be mapped (`next_page`), lets the lock go, and takes it again for the next chunk. The `mappings` lock is not held at all during the walk. A private mapping's own pages are read the same way first. Nothing fills a page of a leaving region meanwhile, so what is read stays true.
3. **Then as before:** the TLB shootdown (no lock held), the frames freed, the charge given back.
4. **Remove the mark last.** Only then are the addresses free for a new mapping.

If the process ends mid-walk, its tables are gone; `in_chunks` stops and the teardown frees the rest.

The order of locks stays mappings-then-tables wherever both are taken. The walk takes only the tables lock, so it cannot deadlock with a fault. No scheduler lock is touched (Track A: nothing to coordinate).

## How it was checked

- **New host test (`regions.rs`): `a_leaving_region_is_not_given_out_until_removed`.** It models the race named above:
  - two regions fill the area, and one is marked leaving in place;
  - no `allocate` of 1 page, 4 pages or the region's own size gets any of its addresses;
  - once removed, they are given out again.
  - With the old order (remove first), the first `allocate` would succeed inside it.
- **`cargo test --lib` (host):** 337 passed.
- **`cargo check --release`** for x86_64 and AArch64: clean.
- **Not host-tested:** `unmap_memory` and `in_chunks` themselves (the kernel binary has no host tests). The boot tests below cover them.

## Bugs

**1. A large `munmap` kept interrupts off for its whole walk** (above).
- Evidence: `oom-stall-1`'s reading of `unmap_memory`. The cost per page is from its host measurement: 70 ms natively for 16M walks, so about 4 µs a page under emulation by the same estimate. 393,216 pages is then about 1.6 s.
- Fix: the leaving mark and the chunked walk.
- Proof: the host test above; the boots below when they run.

## What is still missing

- **`mprotect` and `MADV_DONTNEED` (`protect_memory`, `discard_memory`)** still walk a touched range in one hold of both locks. They change a region that stays: marking it leaving would refuse its faults meanwhile. They need their own design - for instance, the region split so the part walked is marked - and are left in K?-long-unmap.
- No measurement under emulation yet of a large `munmap`'s longest interrupts-off stretch, before and after. A night experiment: `bigmem` with `munmap` of 1.5 GiB touched, the `[clock] CPU 0 had no tick` lines counted, main against this branch.

## Testing note

Boot tests (when tests run again):
- `bigmem64-test` and `aarch64-bigmem-test` (a large touched `munmap`);
- `pages64-test` and `aarch64-pages-test` (big pages unmapped whole);
- `fault64-test` (a touch of unmapped memory);
- `protect64-test`;
- `aarch64-conformance-test` and `conformance64-test`.

A program touching memory it is unmapping on another thread now faults at once - as on Linux, where the order is not promised.
