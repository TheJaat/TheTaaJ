# swap-margin-1 (E5, K208): swapd keeps its pages in memory it took at its start, so a file service restart no longer costs the program that swaps

*Journal entry · TheJat-WSL, 2026-12-29 (M5). On stack-night-5 (6b5a43ea2; its kernel 542fb823). TheTaaJ: `swapkeep/src/pending.rs` (new, with host tests), `swapkeep/src/kept.rs` (the cap), `swapkeep/src/limits_tests.rs`, `swapkeep/src/lib.rs`, `user/src/bin/swapd.rs`, `user/src/bin/memd.rs` (its line), `docs/items/era-16.md` (K288's row). TheKernel `swap-margin-1`: `kernel64/scripts/swap-test.sh` (MaK's test-side race).*

## Why

MaK's round 5 (mail 639), aarch64-swap-test with fs killed while the second `swapcheck 160` was swapping, under twenty busy loops on the host: `[memd] no memory left: 77 "swapcheck" ended, which had 95 MiB, for 65 "swapd" waiting`. On a quiet host, with fs killed at the very start, the same end "for fs waiting". MaK's question: is swap-restart-1's margin (3 x reserve + 256 frames above the reserve, room for the file service and swapd, which do not wait where programs do) too thin under load?

The margin was not the cause. swapd was taking it.

## Bugs

1. **swapd grew by up to twice what it kept, in the margin, while the file service it writes through was gone.**
   - While writes fail (the file service killed, restarting or busy), swapd keeps the pages it is sent in its memory and tries again each second (swapd-safe-1), up to `swapkeep::kept`'s cap, then 16 MiB (mail 492). Each page kept is the frame the kernel freed when it sent it, so keeping looks free. It was not:
     - the bytes were a `Vec` that grew by doubling: going from 8 to 16 MiB takes 16 MiB new while the 8 are still held;
     - each failed write (every second) copied what was left into two new lists (`write_pending`'s `left` and `left_data`) while the old ones were held: as much again;
     - each page dropped (`drop_pending`: a FORGET, or an object gone) and each give-back did the same.
     - swapd is a service: it takes frames down to the kernel's reserve, not the swap level. So it ate the room swap-restart-1 had left for the file service to start in, reached the reserve, and waited for memory itself. memd then ended the only program there was: the one whose pages swapd was keeping.
   - Evidence (reproduced here, not only read from MaK's log): a test build of stack-night-5's swapd whose writes are refused as by a busy file service (`Busy`, which swapd takes as passing) for 30 s from its 100th write, swap64-test under KVM:
     - `[swapd] 53 pages not written: ... - kept in swapd's memory, tried again each second`
     - `[process] 86 "swapcheck" killed: out of memory - the machine has none left, and it was chosen, with 67 MiB`
     - `[memd] no memory left: 86 "swapcheck" ended, which had 67 MiB, for 70 "swapd" waiting, which has 18 MiB` (Bug 2's line). MaK's line, with the file service still alive: swapd alone, keeping, was enough.
   - Fix: `swapkeep::pending::Waiting` holds the pages waiting and their bytes in memory taken once, at swapd's start, and touched (written with ones, so the frames are there when memory is short).
     - Every change is made in place: a write sorts the list by place and writes runs side by side through a run buffer of one batch; what failed and what came after stays, the bytes moved down over what was written; a drop or a give-back does the same (`keep`). Nothing grows.
     - The order is kept as the bytes came: a page kept twice waits twice, and the later copy is the later in the list, what a FILL reads and what a write writes last. Sorting for a write is by (place, arrival), so the order of two copies of one page never depends on the sort.
     - The cap is now 1 MiB, four batches (`kept::MAX_BYTES`). Taken at the start, it costs the machine always, and 16 MiB was a twelfth of a 192 MiB one. More kept does not keep the machine going while the file service restarts. Stopped sooner, swapd leaves the pager channels full, the kernel counts reclaim as held up, and the programs swapping wait at the swap level, up to a minute (m5-swap-1), not in the file service's room. A working disk is written at one batch (`order::BATCHES_WAITING`), so it never meets the cap.
     - The services on the file service's restart path keep their heaps out of swap (init, fs, disk, registry, swapd, `swap no`), so none of them waits on a FILL parked behind a full channel.
     - Left, small: a give-back (only while swap is full) still makes its own lists, a few KiB at 256 pages, freed each time; a FORGET's list of places too. They take no lasting room.
   - Proof:
     - Host: `swapkeep::pending`'s five tests: the memory taken and touched at the start; `keep` in place and in arrival order; a write's runs, bounded by the run's room, and the later copy last; a failed write keeping its run and the rest and dropping what was written; 300 random runs of 200 pushes, drops and writes that fail now and then, against a model of the file: every place reads its latest bytes after every step, and no step changes a capacity. Seven hand mutations each fail them (a script swaps the line, runs `cargo test`, and restores it): sort by place alone with copies reversed; `keep` without ordering by arrival before moving bytes; a run past the run buffer; a failed write dropping its own run; a write going on after a failure; `latest` finding the first copy; the bytes not touched at the start. Restored, all pass. `limits_tests`'s cap test has the new numbers, and swapd's own batch in each page size (4, 16, 64 KiB: four batches, 1 MiB).
     - The machine, the same injected test build on this branch's swapd: `[swapd] 256 pages kept in swapd's memory ...: no pager channel read until half are gone`, then `the file service takes pages again: every page kept`; both swapchecks `every page as written`, swap64-test passed.
2. **memd's line did not say what the waiter held.** Round 5's line could not show that swapd had grown. It now ends `..., for 70 "swapd" waiting, which has 18 MiB`. memory-manager-test.sh's pattern is not anchored at the end; tools/faults.py and tools/soak.py match only `[memd] no memory left`.
3. **aarch64-swap-test's own race (MaK's finding, fixed here the same way as MaK's uncommitted change).** The first swapcheck can outlast the eight 90-second waits (MaK: 1089 s quiet, 2074 s loaded); then `swapcheck 160 &` and `service kill fs` were typed while it still ran, and the end's `next~~` took the first's line for the second's.
   - Fix: 24 waits (2160 s); the kill waits for init's `started swapcheck` line and for the kernel's `sent to their pagers` line, both after the second's Enter; the end still waits with `next~~` after the kill. MaK's version counts with `see~~`, which on AArch64's typist counts past the last Enter, but qemu-boot.sh's `see~~` takes the text anywhere in the log, so on x86 it would take the first swapcheck's line at once.
   - The pagers line is said at the first page sent and then each 4096: on 64 KiB pages that wait may run out, and the kill still lands while the second swapcheck runs (the comment says so; the independent review's remark).

## What was not done, and why

The proposal was also that memd should spare a program whose pages are being sent to swap while swapd or fs waits. It is not in this branch:
- With swapd no longer growing, nothing in either log needs it: the file service's room is what swap-restart-1 left it.
- It would need a new field in `MEMORY_HOLDERS` (an ABI change), and sparing that program frees nothing: the waiter then waits out its 5 s and the kernel ends it (out_of_memory), the file service among them, which is worse than the program. A program running past the machine through swap is exactly what memd must still be able to end.
- If a run still ends a swapping program for the file service, Bug 2's line now says how much each held, which is what deciding needs.

## Tests

Every cargo test capped (`systemd-run --user --scope -q -p MemoryMax=3G -p MemorySwapMax=0 -- nice timeout`).
- `cd swapkeep && cargo test --release`: 22 passed (5 new), 0 failed. The seven mutants: each 1-3 tests failed; restored, 22 passed.
- `cd user && cargo check --release --bin swapd`, `aarch64-unknown-none` and x86-64: no warning.
- `sh -n kernel/kernel64/scripts/swap-test.sh`.
- The A/B above (Bug 1), swap64-test with writes refused for 30 s: stack-night-5's swapd ended swapcheck "for swapd waiting, which has 18 MiB"; this branch's passed.
- aarch64-swap-test, both from copies of the image and the test so the tree could be built meanwhile, with nice busy loops on the host (load 20-39 with other lanes' work):
  - stack-night-5 with the test fix, 20 loops: passed, 1652 s (first swapcheck 39023 ticks, second 35301); fs restarted in 151 ms, so this host did not open the window MaK's did, which is why the injection is the proof;
  - this branch, 8 loops (28 while the other ran): passed, 1328 s (41150 and 35460 ticks).
- Boots of this branch's final build: the Testing note.
- An independent review of the diff: no correctness bug; three low remarks (the pagers wait's comment, fixed; a long timeout if the second swapcheck ended before the kill, which does not pass wrongly; the give-back's small lists, said above), and K288's row still saying 16 MiB, fixed.

## The goals

| Goal | Kept? How |
|---|---|
| Secure | Unchanged: the pages kept are still only the sealed bytes they were, in swapd's memory; nothing new is given or shown |
| Fast | A working disk is written as before (runs now at most one batch per request). The program swapping no longer dies at a file service restart |
| Reliable | swapd's memory is fixed at its start: it cannot eat the room a restarting file service needs, and memd no longer ends the program for swapd. The test no longer races |
| Small kernel | Nothing in the kernel; one small host-tested module in swapkeep |

## Testing note

This branch's final build, on TheJat-WSL, 2026-12-29, all passed:
- swap64-test, swaplimit64-test, heapswap64-test, pagerrestart64-test (x86-64, KVM), two at a time; swap64's swapchecks 5081 and 4030 ticks;
- aarch64-heapswap-test;
- aarch64-swap-test from a copy of the final image and test, with 20 nice busy loops on the host (load 20-25 with other lanes' work): passed, 1370 s (first swapcheck 38960 ticks, second 31155), fs restarted during the second.

For the full test: aarch64-swap-test on a loaded host as in MaK's round 5. A swapping program ended "for swapd waiting" would be this bug again, and memd's line now says how much swapd held. On 64 KiB pages (aarch64-swap with A64_PAGES) the kill's pagers wait may run out after 90 s; that is expected, not a failure.
