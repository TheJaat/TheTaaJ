# evict-race-1: an eviction freed a frame a mapping made meanwhile still mapped

*Journal entry · TheJat-WSL, 2026-12-22. TheKernel: memory_object.rs, reclaim.rs, swap-test.sh; TheTaaJ: pagecheck. Found while porting K208's kernel half (docs/design/k208-kernel.diff), whose MEMORY_DISCARD copied the pattern. On main 3eef8ec80 (TheKernel dd10c87).*

## Why

When memory runs short, the kernel gives back pages of paged objects (K89, E5):
- clean ones, such as imaged's and file mappings, dropped;
- swap ones sent to their pager first.

A page is taken out of every mapping of its object, then its frame is freed. If any mapping kept the page, the frame would be freed under it: whoever is handed the frame next shares it with that mapping. That is a use-after-free of physical memory, readable and writable from user space.

## The bug

`reclaim::take_pages` looked at the object's mappings **once**, before its loop:

```
let mappings = paged.mappings();
for each page n, from the hand on:
    begin_eviction(n)                 -- Present -> Evicting, under the pages' lock
    unmap_paged(each of `mappings`)   -- the page out of each
    (store it at the pager, if swap)
    end_eviction(n); free(frame)
```

`process::map_memory` of a paged object registers the new mapping (`mapped_at`), then, under the pages' lock, maps every page that is Present.

**The sequence:**
1. take_pages looks at the mappings.
2. A process maps the object: it registers, and maps page n, still Present.
3. take_pages' `begin_eviction(n)` makes n Evicting, unmaps it from the mappings it looked at (not the new one), and frees the frame.

The window is the whole loop, not an instant: a page at a time, a TLB shootdown each. A mapping made at any point in it keeps every page evicted after it.

**Reachable by** any paged object mapped while reclaim takes its pages: a program started from an image, or a file mapped, while memory is short.

## What changed

- **TheKernel memory_object.rs:**
  - `Paged::mapped_count` counts the mappings added. `mapped_at` bumps it after the push, under `mapped`'s lock.
  - `mappings()` returns the count with the list.
  - `mappings_since(&mut seen)` takes the list again only if the count moved.
- **TheKernel reclaim.rs:** `take_pages` calls `mappings_since` after each `begin_eviction`, before unmapping.
- **Why that is enough:**
  - map_memory bumps the count before it takes the pages' lock to map, and begin_eviction takes the same lock. So a mapping that mapped the page is seen by the look after begin_eviction.
  - A mapping made later finds the page Evicting and does not map it; its first touch waits for the eviction to end.
- **No allocation per page:** the list is taken again only when a mapping was added. Reclaim runs when memory is short.
- **TheTaaJ pagecheck, the check:** while memory is made short (the ballast), a third thread maps the object, holds the mapping 2 ticks, reads two words of every page through it, unmaps it, and does it again. It says `pagecheck: N mappings made and read whole while memory was short; every byte as the pager gave it`, or `WRONG: K words read wrong through them` and exits 9.
- **TheKernel swap-test.sh:** checks that line.

## Bugs

1. **The race above.**
   - Evidence: the code, as read above.
   - Cause: the snapshot taken before the page was Evicting.
   - Fix: the look again after.
   - Proof: the reading above. No boot has hit it, on main's kernel (evrb) nor in three mutants with a wide window (Tests): what a boot shows is that the fix keeps every byte right under the same window (evfw).
2. **My check broke pagecheck's own count (found by aarch64-swap-test).**
   - Evidence: evr1's aarch64-swap-test, "0 pages given back meanwhile and asked of the pager again", then "76 mappings made", and pagecheck ended 7. On x86-64 the same boot said 384.
   - Cause: the pages asked for again were counted only after the mapping thread had ended. That thread reads every page while memory is short, and asks for each page given back before the last read does. Emulated, it is slow enough to have asked for all of them.
   - Fix: the count starts before memory is made short. A page asked for after the first two reads was given back, whichever thread asks for it.
   - Proof: evr2a (Tests).

## Tests

Boots by TheJat-WSL, 2026-12-22, one at a time:

- **The check on main's kernel** (evrb: TheTaaJ b4bd0a2ae, TheKernel 856984e, no fix): swap64-test passed. The race was not hit by chance.
- **The fix** (evr1: TheKernel 4778b48): swap64-test passed, with `pagecheck: 70 mappings made and read whole while memory was short; every byte as the pager gave it` and 384 pages given back meanwhile. aarch64-swap-test failed, on my own count (Bug 2).
- **With Bug 2 fixed** (evr2/evr2a: TheTaaJ 0255aac9b, TheKernel 4778b48): swap64-test passed (21:04-21:05) and aarch64-swap-test passed (21:05-21:08):
  - `pagecheck: memory short after 129 MiB taken; 3968 pages given back meanwhile and asked of the pager again; every byte as the pager gave it`, `71 mappings made and read whole`;
  - `... 143 MiB taken; 2176 pages given back meanwhile ...`, `76 mappings made ...`.
- **No mutant boot has shown the race; it is shown by reading the code (above).** The tries, none pushed:
  - **evrw:** its build (f75de28) called `crate::arch::delay_us`, which the kernel does not export, and did not build. It proves nothing.
  - **evrw2** (TheKernel 0db8428: main's reclaim waiting 20 ms after its look at the mappings, for every object): swap64-test failed, but not on pagecheck, which read every byte right. The waits made fs so slow that init restarted it six times and gave up. swapd then lost the pages it could not write: a bug of its own, swapd-keep-1. This run says nothing about the race.
  - **evw3** (TheKernel c24b35a: the 20 ms only for pagecheck's object, and every frame reclaim frees filled with 0xA5, so a stale mapping would read that rather than the old bytes): swap64-test passed, with 74 mappings read whole. The window did not meet a mapping being made on another CPU: reclaim runs one at a time, and a mapping thread that runs reclaim itself looks after its own mapping is registered.
  - **evfw** (TheKernel 98af072: the fixed kernel with the same window and poison): swap64-test passed. The fix does not break under the window.
  
  So the race's proof is the reading, and that main's check passes (evrb) proves only that it is rare. A sure trigger needs reclaim on one CPU held in the window while another maps. A boot cannot arrange that reliably without a test hook in the kernel, and I did not add one.
- Host, on 0255aac9b (2026-12-23): servicefile's `cargo test --release`, `make idl-check`, `make libc-test` and lanes-check passed; `cargo check --release` of user/ on x86-64 and AArch64, and of the kernel on x86-64, with no warning. The kernel for AArch64 was compiled with no warning in this branch's AArch64 boot (evr2a, aarch64-swap); its `cargo check` on the host needs the AArch64 programs built first. journal-check and ready-check passed with this entry in the branch.

## Not done

- **`mapped` never drops the entries of mappings unmapped by a process still alive**, only those of processes that ended. A program that maps and unmaps one object over and over grows the list, and each eviction walks it, passing over the stale ones. It was so before; pagecheck's thread makes a few hundred. Counting the unmaps would let them go.

## The goals

- **Security:** no frame is ever reachable from two places once freed.
- **Simplicity:** one counter, one look again.

## Testing note

Start: `make run64` (192 MiB).

| Type | You should see |
|---|---|
| `pagecheck` | `pagecheck: 512 pages read: 512 asked of the pager, 0 more read again`, then `pagecheck: memory short after N MiB taken; M pages given back meanwhile and asked of the pager again; every byte as the pager gave it` and `pagecheck: K mappings made and read whole while memory was short; every byte as the pager gave it` |

Automated: `make swap64-test`, `make aarch64-swap-test` (both in `make test64`).
