# The deferred create's slowdown, bisected to its one commit - and left off (smallfiles-4)

*Journal entry #NNN · J115's next step: smallfiles-3's open question, on branch `smallfiles-4` from `watch-sweep-1` (smallfiles-3 with watch-sweep-1). Written on TheJat-WSL, 2026-12-11. The file service's timing points only; no change to what the service does.*

## Why

smallfiles-3 built a create answered before its commit (`etc/fs-defer`). It made a 100-byte file 22% faster to make: one commit instead of two. But every request after it got slower in the guest, by 13-16 µs a lookup or read and about 100 µs a removal, for no cause smallfiles-3 could find. It ruled out:
- the timed wait;
- disk reads;
- the heap;
- memory;
- leaks of open files, streams or watches;
- the look for more requests;
- answering early in itself;
- TaajFS's logic on the host.

It shipped the deferral switched off. This entry is the next look.

## What was done

**1. The change, bisected.** Deferral is three things at once: the OPEN is answered before its commit; the made file stays held across the wait for the next request; and it is committed together with that request's change. Each was tried on its own (QUICK runs, 1000 files, KVM):

| Variant | Answered early | Held across the wait | One commit with the next change | Lookups after, 100 B | Reads after, 100 B | Made, 100 B |
|---|---|---|---|---|---|---|
| Off (smallfiles-2's way) | no | no | no | 31.3 | 68.1 | 1037 |
| Answered early, committed at once (smallfiles-3) | yes | no | no | 27.6-32.6 | 60-69 | 944-996 |
| **Split** (new): held across the wait, committed alone when the next request comes | yes | yes | no | 33.7 | 73.4 | 1212 |
| **On** (smallfiles-3's `etc/fs-defer`) | yes | yes | yes | 41.5 | 92.7 | **786** |

The slowdown comes with the one commit for the file made and its data: nothing else. The one commit is also the whole gain: split and answered-early make a file no faster than off.

**2. Where the time goes,** with the file service's timing points (`etc/fs-times`), now also counting every block read per request, from memory or from the disk. Off and on, the same image, one run each:

| In the 100 B phase, per request | Off | On |
|---|---|---|
| STAT by name: `fs`'s serve step | 20.6-22.5 µs | 25.5-26.4 µs |
| STAT: blocks read (from the disk) | 5.0 (0.0) | 5.0 (0.0) |
| READ: serve | 25.0-25.3 µs | 30.8-31.5 µs |
| READ: blocks read (from the disk) | 6.0 (0.0) | 6.0 (0.0) |
| REMOVE: serve | 55.5-60.4 µs | 60.4-78.5 µs |
| REMOVE: blocks read | 22.8-23.0 | 22.8-23.0 |
| every other step | the same | the same |

**The same blocks, the same number of them, none from the disk, and more time inside `fs` for each.** So it is not the tree walked, not the cache missing, not the free map (a READ does not touch it), not a handle per held file (none is held then: the counts are taken in phases where nothing is), and not a timer (smallfiles-3's run with no deadline was as slow). It is the cost of the same work in the guest. Those reads differ from the host's in one way the host cannot show: the guest's memory runs under nested paging, where a TLB miss walks two sets of tables. A different order of the cached blocks' memory after the one commit could cost that. I could not show it: there is no counter of TLB misses in the guest, and the profiler (K140) cannot attribute time inside a program.

**3. The decision.** The fix asked for was "if the fixed deferral is faster or equal everywhere, make it the default". It is not fixed, and the only variant that keeps the gain is the one with the slowdown. So `etc/fs-defer` stays off by default, as smallfiles-3 left it, with every durability promise smallfiles-3 listed. Turned on, it is still a fair trade for a workload that makes many small files and looks few of them up, but that is a user's choice, not a default.

**On the checks asked for:**
- **`portwait-1`** (a wait whose deadline is gone answers at once) is **not in this base**: TheKernel's `114a631` is not under smallfiles-3's kernel. It concerns a deadline already past. The deferral's deadline is in the future, and smallfiles-3's run with no deadline at all was as slow, so it is not the cause here; it should still be merged.
- **The deadline is not re-armed per request:** it is set once, when the first file is made and held (`get_or_insert`), and cleared when that is committed. Reads never set it.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How to bisect | The deferral's three parts one at a time, in builds of their own | Turning knobs in one build: the parts are not independent knobs in the code |
| What to count | Every block read per request, from memory and from the disk, in the timing points | A host reproduction: three of them in smallfiles-3 showed nothing, so the cause is the guest's |
| The default | Off | On: faster at one thing, slower at the rest, for a cause not found |

## Bugs

1. **The deferral's slowdown:** found to come with the one commit for a file made and its data, and with the same blocks read. Not fixed (see above), not the default.
2. **None in the code this branch changes:** it adds a count to the timing points, off unless `etc/fs-times`.

## How I checked it

- **QUICK runs** under the lock, one at a time, each its own disk: off, on and split once each; then the timed pair (off and on with `TIMES=1`). Few runs on purpose: MaK-WSL's night test shared the lock.
- **`fileserver`: 98 host tests; `taajfs`: 182.** Nothing in them changes here.
- **Boot tests,** under the lock, one at a time: `boot64-test`, `aarch64-test` (from `touched-parts.py`), `fsbench64-test`.

## Not done

1. **Show the guest's cost per block:** CPU counters through the hypervisor (`perf kvm` on the host, if allowed), or a build of `fs` with its symbols, profiled. Then test the nested-paging lead directly: the cache's blocks in one contiguous arena instead of a `Box` each.
2. **`portwait-1` merged under this branch's work.**
3. **The deferral as the default:** only after (1) explains the slowdown and a fix keeps the one commit's gain.

## Testing note

- `QUICK=1 TIMES=1 make smallfiles64-test`, with and without `DEFER=1`: the times lines end in `N blocks read each, M of them from the disk`.
- The bisect's builds were one-line changes, not committed. Their results are in the table above.
