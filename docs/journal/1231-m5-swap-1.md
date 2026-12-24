# m5-swap-1: a first touch waits for a pager that is behind - swapcheck was ended with the machine out of memory

*Journal entry · MaK-WSL, 2026-12-23. On m5-all-1. TheKernel: `kernel64/src/reclaim.rs` (`held_up`, `take_pages`), `kernel64/src/process.rs` (`paged_fault`'s first-touch wait).*

## Why

The full test64 of m5-all-1 (82384d19c, TheKernel bfb1242) failed swap64-test and aarch64-swap-test, both with `FAIL: swap memory was not read back as written`. The two tests pass on main, so M5 broke them.

## Bugs

1. **swapcheck was ended out of memory, with swap ready and most of its memory never sent to it** (from k289-1 together with swapd-safe-1, both M5).
   - Evidence (`swap64.log` and `swap.log` of that run):
     - x86-64: `[process] 81 "swapcheck" killed: out of memory - the machine has none left, and it was chosen, with 128 MiB`, then `[memd] no memory left: 81 "swapcheck" ended`. The second swapcheck the same, with 129 MiB.
     - AArch64: the same twice, with 144 MiB.
     - swapd was ready (`memory swapped to /var/swap, up to 512 MiB`) and served both sessions (`heaps' sessions (K208): 2 open`, swapcheck's heap and its `Swap`).
     - Between swapcheck's start and the kill, the kernel's only reclaim line is `memory short: 2496 clean pages of paged objects given back, 36 sent to their pagers first` (`2432 ... 36` on AArch64). It is said again every 4096 pages, so fewer than about 4100 pages (16 MiB) went to swapd, while swapcheck held 128-144 MiB. On x86-64 the kill came right after `[fs] memory runs low: the block cache gives back 136 of its 1160 KiB`, and on AArch64 the second kill right after fs's same line.
     - On main (TheTaaJ-sched's `swap64.log` of 2026-12-16) the same step logs 31, 4146, 8271, ... 20615 pages sent, and swapcheck finishes.
   - Cause, in two parts:
     - **k289-1 changed how swapcheck's memory is made.** Before, `Swap` was LiveMemory: swapd made the object without ZERO, so every first touch was a FILL that swapd answered with MEMORY_SUPPLY. That made room first (K89) and went at swapd's pace, and the pages counted against swapd, which memd never ends. Since k289-1, `Swap` is a session's piece made by swapcheck with `SWAP | ZERO`. A first touch is zero-filled by the kernel in `paged_fault` and counted against swapcheck, the way a swapped heap is.
     - **That path's wait gave up while swapd was only behind.** A first touch while memory is short waits for reclaim, but since swapd-safe-1 only while `reclaim::given()` moves. After `IDLE_TICKS` (10 ticks, 100 ms) with nothing given back, the touch notes reclaim stalled and takes its frame, and later touches do not wait at all until something is given back. Reclaim sends swap pages as STOREs on the pager channel, which holds 32 messages (CHANNEL_QUEUE_MAX). When it is full, nothing more can be given back until swapd has read the 32 and written them through fs, sealed. Any write that took longer than 100 ms (fs shrinking its block cache at the pressure signal, the line just before each kill) was taken as "nothing more can be taken". swapcheck, writing a page per fault with no system call, then took every frame between the pressure level and the kernel's reserve (about 1400) in milliseconds. Its next fault found none, waited for the memory manager, and memd ended the program with the most: swapcheck, now that its pages are its own.
     - heapswap pressure 160, the same ZERO path, passed in the same run, with fs's pressure lines alternating with `no longer short`. Its writes kept within 100 ms; swap-test's fs had been shrunk by pagecheck just before. The margin was timing, not design.
     - swapd-safe-1's rule was for the case where short stays true with nothing to take: every swap page already out, or the shortage made by reserved memory or the kernel. Then each first touch had waited 2 s. A full pager channel is not that case: pages are there to take, and the pager will read them.
   - Fix (TheKernel):
     - `reclaim.rs`: `take_pages` says whether it stopped at its pager's full channel. `reclaim` records `HELD_UP`, meaning it gave back less than it wanted and a channel was full. `held_up()` reads it.
     - `process.rs`: the first touch's idle limit is `IDLE_TICKS` (10) as before, but `WAIT_TICKS` (200, the wait's own cap) while reclaim is held up, read again after each tick's `make_room`. Stalled is noted only when the idle count reaches the limit in force.
     - A deaf pager (never reads) costs one 2 s wait, then the stall is noted and later touches go on as swapd-safe-1 made them. Reserved memory with nothing to take still gives up after 100 ms.
     - Not changed: the test, memd, k289-1's accounting (swap memory is counted against its program, as K289 meant), the channel's size.
   - Proof: from the logs and the code (above); the kernel's `cargo check`. The boots are queued behind the full test's lock: see Tests.

## Tests

- Host: TheKernel's `cargo check --release` for x86-64 and `aarch64-unknown-none` (each forced to recheck `reclaim.rs`): no warnings. The program stand-ins it needs were all present; none was made.
- The first queued runs (on b09fcd5b2) failed for another cause: init killed at every boot (m5-boot-1, bug 13), swap64 never reached its steps.
- With bug 13 fixed (m5-all-1 04043cfdf), each alone under the lock, 2026-12-23: swap64-test **passed** (17:10-17:19Z), heapswap64-test **passed**, aarch64-swap-test **passed** (17:21-17:28Z).

## Not done

- The boots above, until they run.
- Not measured: how long swapd's turn of 32 pages takes, at its worst, through fs on TCG. 2 s is the wait's old cap, kept. A swapd slower than that for a whole turn would still let a toucher take the last frames.
- reclaim's hand still steps past a page whose STORE did not fit. That page stays present until the hand comes round again: in a 160 MiB piece, after 40960 steps. Harmless, but it is not "the one just filled is the last to go".

## The goals

Reliability: a program using swap is not ended for being faster than the disk, when swap has room. Simplicity: one flag, read where the wait already is; the stall rule keeps its meaning (nothing to take), and is not applied to a pager that is only busy.

## Testing note

Start: `make run64` with `MEMORY=192M` and a disk with room for /var/swap (as `make swap64-test` makes).

| Type | You should see |
|---|---|
| `pagecheck` | `pagecheck: memory short after N MiB taken; ...` |
| `swapcheck 160` | `swapcheck: 160 MiB of swap memory: 40960 pages written and read back in N ticks; every page as written`, and no `killed: out of memory` |

Automated: `make swap64-test`, `make aarch64-swap-test`, `make heapswap64-test`.
