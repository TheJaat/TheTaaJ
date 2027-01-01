# k92-objects-design-1 (K92): the shared zero page for memory objects' unwritten pages - a design, not built

*Journal entry · TheJat-WSL, 2026-12-24 (M6). On main 0b4431645; documentation only, no code, the kernel unchanged (8fb4aad). Read: `kernel64/src/memory_object.rs` (`Paged`, `Page`, `fill_zero`, `begin_discard`, `mappings`, `mappings_since`), `kernel64/src/process.rs` (`fault_in_now`'s ZERO path, the zero page's handling in unmap and free), `kernel64/src/mm.rs` (the zero frame), entries 273 (memory-5, K92's first half) and 1222 (k289-1). The item's row: "Left: the zero page for memory objects' pages". An earlier TheJat-WSL developer judged it too risky to build without a design; this is that design, and the same judgement.*

## Why

Entry 273 gave reserved memory (a program's own heap and stack) the shared zero page: a page read before it is written maps one read-only frame of zeros, uncharged, and gets its own frame only on the first write. Memory objects never had it:

- **A plain object (MEMORY_CREATE, `MemoryObject::new`)** takes all its frames at once, zeroed. Such an object has no unwritten page to share, and making it lazy is a different item (it would turn every object into a paged one).
- **A ZERO paged object (K208)** fills a Fresh page with a frame of its own at the first touch, read or write (`Paged::fill_zero`, from `fault_in_now`). Since k289-1, a session's swap memory is such an object, so with swap on, a program's heap is one. A heap read before it is written - a calloc'd table only partly filled, a sparse array, a scan of memory never used - now costs a frame per page and a charge to the program's limit, where with swap off it cost nothing (entry 273). Swap gave back part of what K92 saved.

## Design

1. **A read fault on a Fresh page of a ZERO object maps the zero frame, read-only, and leaves the page Fresh.**
   - This is done in `fault_in_now`'s ZERO path, under the pages lock, which is the lock any mapping of a page holds (`with_pages`).
   - It is not charged and not owned, like reserved memory's zero page: `process.rs` already passes over the zero frame when it unmaps and frees (`unmap-walk-1`'s bug 1, and the free path's "nobody's to give back").
   - The object's state does not change, so the eviction, discard and pager paths see exactly what they see today.
2. **A first write, wherever it comes from, makes the page Present, then takes the zero frame out of every mapping of that page.**
   - The write can be a program's write fault, the kernel's `copy_to_user`, or a second process's write.
   - The removal uses eviction's protocol: `mappings()`, then `mappings_since()` after the state change. A mapping added in between found the page Present under the pages lock, so it mapped the new frame, never the zero frame (evict-race-1's ordering).
   - Each mapping's entry is cleared only if it names the zero frame. The TLBs are shot down before the writer's own entry is made writable.
   - The other mappers fault again and map the Present frame.
   - This is the step that makes a shared object stay coherent: without it, a reader in another process would go on seeing zeros after the write.
3. **The write fault on a zero entry inside an object's mapping** is recognised by its frame (the zero frame) and the mapping's object. It goes to step 2, not to copy-on-write or reserved memory's path.
4. **Discard (MEMORY_DISCARD) needs no change.** A Fresh page stays Fresh, and any zero entries stay right. A Present page goes through Evicting as today, and its readers fault again onto the zero frame.
5. **Reclaim needs no change.** The clock hand looks only at Present pages, so a zero-mapped page is never written to swap as a page of zeros, and never counted as resident.
6. **Pagers need no change.** A Missing page (non-ZERO object) is still asked for at the first touch; only ZERO objects' Fresh pages take the zero frame.

## Why not built tonight

- **The risk is silent data loss, not a crash.**
  - A mapping missed by step 2 shows a writer's data to one process and zeros to another, with no fault and no message.
  - A zero entry left writable by a bug lets one program write the frame every program reads as zeros: a leak across every process on the machine.
  - Both are failures a boot test can miss; this needs its own test program (below) and an independent review, the way k251-1's handle move had one.
- **Step 2 runs with no rmap of its own.** It relies on the ZERO object's `mapped` list being complete. That list exists for eviction and is exercised by swap tests, but no test today has two processes reading and writing one ZERO object at the same time.
- **The gain is not measured.** Nobody has counted how many of a heap's first touches are reads. A boot that counts read-first touches of ZERO objects (a counter in the ZERO path; swapcheck, the desktop with swap on, a compiler run) should come first. If reads are rare, the item closes as "measured, not needed".
- **No narrower form is safe.** Restricting it to "an object mapped once" does not help: a handle can be duplicated or sent and the object mapped again later, so the second mapping's first write needs all of step 2 anyway.

## What changed

- `docs/journal/1292-k92-objects-design-1.md`: this design.
- `docs/items/era-16.md`: K92's row points here.

## Bugs

None: no code changed. One fact found while reading, for the row: since k289-1, swap memory is a ZERO paged object, so with swap on, a heap read before it is written gets a frame, where entry 273's zero page made such a read free. This is no regression of k289-1's own goal (swap counted against its program), but it is a cost K92's row did not mention.

## Tests

None run (documentation only). The tests the build will need:

1. **Coherence.** Two processes map one ZERO object, on 1, 2 and 4 CPUs, on both machines. A reads every page (zeros), then B writes a pattern to each page, then A must read the pattern on every page. Then the same with the roles swapped, and with the kernel writing (a `receive` into the object's pages).
2. **Isolation.** After any number of such rounds, a third process reading reserved memory never written must read zeros: the zero frame was never written.
3. **Accounting.** A program that only reads a ZERO object's pages is charged nothing. Its first write to a page is charged one page.
4. **Discard and swap.** After discarding a page with zero entries, the page still reads zeros. Under swap pressure, no zero-mapped page goes to the pager.
5. **Mutants** of step 2's "only entries naming the zero frame" check and of its `mappings_since` call. Test 1 must catch both.

## The goals

| Goal | Kept? How |
|---|---|
| Secure | The zero frame is never writable and never owned; to be proved by test 2 before any merge |
| Fast | A heap read before it is written becomes free again with swap on; to be measured first (the counter boot) |
| Reliable | Coherence of shared objects is test 1's to prove; not built until it exists |
| Small kernel | No new structure: the zero frame, the ZERO objects' mapping list and eviction's protocol, all already there |

## Testing note

**Not booted. No code: nothing to boot.** For MaK-WSL: no test to run. For whoever builds it: the counter boot first, then the tests above. Start: `make run64` (nothing changes).
