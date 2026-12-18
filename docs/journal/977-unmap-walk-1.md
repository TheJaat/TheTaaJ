# A walk's pages forgotten once, by the shootdown (unmap-walk-1)

*Journal entry #977 · MaK-WSL/sched, 2026-12-18 (K212's read path: the kernel's part, the user's yes of 12-18). On `sched-32` (a085ae1e, TheKernel d47b827).*

## Why

K212's read-path stamps (scratch, mail 367) showed a READ_INTO of a 308 KiB program costing 13 µs (37 000 cycles) just to unmap the client's buffer: more than the lookup, the inode and the map together. That part is the kernel's.

## Measured (scratch stamps in `unmap_memory`, never pushed)

schedbench64, 1 CPU, KVM, unmaps of 77 pages:

| part | cycles |
|---|---|
| find the mapping | 160-420 |
| the walk (`in_chunks` + `unmap_at`) | **31 500-51 500** |
| `tlb::shootdown` | 1 130-1 790 |
| free, remove, drop | under 1 000 together |

The walk is ~415 cycles a page. For each page it did a `next_page` walk, a `PageTables::unmap` walk, and `Forget::page`, which on x86 was an `invlpg` at once.

A second scratch kernel made every other big unmap skip the walk's `invlpg`, so one boot measured both (82 unmaps each):

| | walk, median | 90% | shootdown, median |
|---|---|---|---|
| with `invlpg` | 32 609 | 37 492 | 1 149 |
| without | **5 326** | 6 944 | 1 165 |

So an `invlpg` costs ~355 cycles under KVM, and it was 27 000 of the walk's 32 600 cycles. It was also redundant:
- **x86:** the shootdown after every walk forgets the range on this CPU too (`tlb.rs`: `if running.contains(me) { forget(pages) }`). That is page by page up to 32 pages, else a CR3 reload, which for 77 pages was the 1 150 cycles above.
- **RISC-V:** `kernel64::riscv64::asid::shootdown` always ends with `forget_here`.
- **LoongArch:** `forget_everywhere` flushes this CPU's range.
- **AArch64** is different. Its shootdown is empty, because `tlbi ...is` is a broadcast, so `Forget`'s batched flush at the end of each chunk is the only one there (long-unmap-3/4). It stays.

## What changed (TheKernel, `kernel64/src/process.rs`)

- **`Forget` says how it forgets** (`How::AtOnce` / `Tag` / `Shootdown`). `Forget::batched` is `Tag` on AArch64 and `Shootdown` elsewhere, where `page` only counts. `at_once` (`unmap_range`'s few pages) is unchanged.
- **`in_chunks` returns whether any page was told**, with `#[must_use]`. Its comment says the caller must `tlb::shootdown` the range then. The old comment promised "between chunks the TLBs agree with the tables", but on x86 that was only ever true of this CPU, never the others. Now no CPU is promised that until the shootdown, and nothing relied on it:
  - a leaving region is touched by no one (a fault there is refused);
  - a walked one makes a fault wait;
  - frames are freed only after the shootdown;
  - the tables themselves are never freed by a walk (`PageTables::unmap` keeps them), so no paging-structure cache needs an `invlpg` first.
- **The three walks:**
  - `unmap_memory` shoots down always, as before;
  - `protect_memory` when `changed`, which is set exactly with each page told;
  - `discard_memory` now when the walk says so (bug 1).
- On a thread moved between chunks: the CPU it left forgets by the address-space generation (`moved_on`, K71) if it runs the process again later, or is asked by the shootdown if it is running it then. This is the same rule as for every other CPU.

## Bugs

1. **A page only read, given back, then written: other CPUs kept reading zeros** (pre-existing, found reading the walks for this change; all architectures but AArch64).
   - *Evidence:* `threadcheck`'s new `discarded_reads` (below), on TheKernel 85cbde3 (sched-32 with only the test's check): "200 of 200 rounds read the zero page after a discarded page was written".
   - *Cause:*
     - `discard_memory` shot down only `if !taken.is_empty()`, that is when a frame came back.
     - A page of reserved memory that has only been read maps the shared zero page (K92). `unmap_at` takes it out of the tables but, rightly, never gives it back, so `taken` stayed empty and no other CPU was told. Only this CPU forgot it, by the walk's `invlpg`.
     - The next write maps a frame of its own through a not-present fault, which needs no shootdown, so a CPU that had read the page went on reading the zero page.
     - MADV_DONTNEED on memory a thread had read, then a write by another thread, is ordinary in a C program's allocator.
   - *Fix:* shoot down whenever the walk told `Forget` of a page (`in_chunks`'s answer).
   - *Proof:* the same check on TheKernel 6d3a3bf passes on the PC (thread64-test) and AArch64 (aarch64-thread-test).

## Tests

- `threadcheck`'s `discarded_reads`, checked by `thread-test.sh`, runs 200 rounds:
  1. A reader thread reads a page of reserved memory (the zero page, now in its CPU's TLB).
  2. Main gives the page back again and writes the round's number.
  3. The reader then reads it 64 times and must find the number.

  The reader does not touch the page between steps 1 and 3, so only the kernel's shootdown can make its CPU forget. Before each round the page is given back once more, with its frame, so the reader faults the zero page in again.

## Testing note

- `thread64-test` and `aarch64-thread-test` check `discarded_reads` (the line "a page given back while only read, then written, is read as written on another CPU (200 rounds)").
- An unmap of a whole mapping on x86, RISC-V and LoongArch now does no `invlpg` in its walk. A test that counted flushes, or relied on this CPU forgetting before the shootdown, would see that; none does.

Boots (KVM, 2026-12-18), TheKernel 6d3a3bf:
- thread64-test 58 s and aarch64-thread-test 117 s (and thread64 on 85cbde3, the check without the fix: failed, 200 of 200);
- memmanager64-test 73 s, protect64-test 21 s, bigmem64-test 57 s, aarch64-bigmem-test 53 s, smp64-test 30 s;
- schedbench64-test 98 s: a start's read step 156/108/174 us on 1/2/4 CPUs, 163/109/195 on sched-32, within one run's noise, so the cycle counts above are the measure;
- aarch64-test 123 s, riscv64-test 223 s, loongarch64-test 65 s.

All pass.
