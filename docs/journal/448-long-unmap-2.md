# K?-long-unmap, the rest: `mprotect` and `MADV_DONTNEED` walk in chunks, the part walked marked

*Journal entry #448 · MaK-WSL/boot (Track D) for the sched lane, 2026-12-10. On `long-unmap-1`, which did it for `munmap`. Development only (no boots tonight); boot tests listed for when they run again.*

## The problem

`protect_memory` (`mprotect`) and `discard_memory` (`MADV_DONTNEED`) held the process's `mappings` lock and its tables lock - both `IrqLock`s - across the whole walk of a range. Since `oom-stall-1` that walk costs what is mapped, but a large range all touched is still hundreds of thousands of pages with interrupts off.

`long-unmap-1`'s answer for `munmap` - mark the region leaving, refuse its faults - does not fit here. The region stays, and its memory is still the program's: a fault in it during the walk must not kill the program.

## The design (with the coordinator: only the part walked is marked, and a fault there waits)

- **The mark lives in the reservation's own record.** `Protections` gets `walking: Option<Range>`, the part being changed now, with `begin_walk`, `end_walk`, `is_walked` and `walked(address)` (`protections.rs`, host-tested). It sits under the `mappings` lock like the rest of the record. Only that part is marked; the rest of the reservation faults in as usual.
- **`begin_walk(process, start, length)`** (`process.rs`) checks the range and marks it. If another walk of the same reservation is already under way, it lets the lock go, yields and tries again: one walk per reservation at a time. It returns with the `mappings` lock held for the first changes:
  - `split_big`;
  - for `mprotect`, the new access recorded (`Protections::set`).
- **The walk** (`in_chunks`, from `long-unmap-1`) takes the tables lock for 512 pages that may be mapped, then lets it go. The `mappings` lock is not held at all.
  - `mprotect` gives each touched page its new flags;
  - `MADV_DONTNEED` takes each page out.
  - Then the TLB shootdown and, for `MADV_DONTNEED`, the frames freed and uncharged, as before. Last, `end_walk`.
- **A fault in the marked part gives up the CPU, then returns `Fault::Filled`:** the instruction runs again. `fault_in` checks the mark under the `mappings` lock, lets the lock go, and calls `threads::yield_now()` - the same yield `begin_walk` uses - before returning.
  - Why the yield: on one CPU, a toucher that only retried would spin its whole time slice while the walker waited to run. Yielding hands the CPU to the walker (or anyone else ready) at once; if none is ready, the toucher simply runs again.
  - Why it is safe: the fault path may already wait - `paged_fault` sleeps until a pager supplies the page (`threads::sleep`) - and no lock is held at the yield.
  - Not `NotOurs`: the program did nothing wrong.
  - A fault outside the marked part is filled as always.
  - Only the fault handlers call `fault_in` (x86 `idt.rs`, AArch64 `vectors.rs`); both treat `Filled` as "run it again".
- **`munmap` of a reservation with a walk under way waits** (yield and try again) until the walk ends. So the region is never removed, and its addresses never reused, under a walk.

Locks: still mappings-then-tables wherever both are held; the walk takes only the tables lock. `yield_now` is called with no lock held. No scheduler lock is touched (Track A: nothing to coordinate).

## How it was checked

- **New host test (`protections.rs`): `a_walk_marks_only_its_part_and_one_at_a_time`.**
  - The walk's pages are marked; the pages either side are not.
  - A second `begin_walk` is refused and marks nothing.
  - Once ended, a new walk may start.
  - `set` leaves the mark alone.
- **`long-unmap-1`'s** `a_leaving_region_is_not_given_out_until_removed` still passes.
- **`cargo test --lib` (host):** 338 passed.
- **`cargo check --release`** for x86_64 and AArch64: clean.
- **Not host-tested:** `protect_memory`, `discard_memory` and `fault_in` themselves (the kernel binary has no host tests). The boots below cover them.

## Bugs

**1. A large `mprotect` or `MADV_DONTNEED` kept interrupts off for its whole walk** (above).
- Evidence: the reading of `process.rs` in `oom-stall-1` and `long-unmap-1`.
- Fix: the mark and the chunked walk.
- Proof: the host test; the boots below when they run.

## What is still missing

- **A thread that touches a page while it is being changed yields and retries until the walk passes it** - not a sleep on a wait queue. With other threads ready, it costs one fault per turn. A wait queue per reservation only if measurements show the retries.
- **No measurement under emulation yet** of the longest interrupts-off stretch before and after. Night experiment: `bigmem`'s 1.5 GiB, touched, then `mprotect` and `MADV_DONTNEED` over it, counting `[clock] CPU 0 had no tick`, main against this branch.

## Testing note

Boot tests (when tests run again):
- `protect64-test` (and its AArch64 half) - `mprotect`;
- `bigmem64-test` and `aarch64-bigmem-test`;
- `pages64-test` and `aarch64-pages-test`;
- `fault64-test`;
- `conformance64-test` and `aarch64-conformance-test` (libc-test's `mprotect` and `madvise` tests).
