# swap-stall-1 (E5, K89): one level for memory being short, and no unmap for a STORE the channel would refuse

*Journal entry · MaK-WSL, 2026-12-24 (M5). On night-r5-1 (52db4d22b; its kernel 12bad40). TheKernel `swap-stall-1` (b9afbdc): `kernel64/src/pressure.rs` (the signal's level), `kernel64/src/memory/reclaim_level.rs` (`short`, a host test), `kernel64/src/reclaim.rs` (`take_pages`), `kernel64/src/memory_object.rs` (`Paged::can_store`), `kernel64/src/ipc.rs` (`kernel_can_send`, the Pressure object's doc), `abi/src/lib.rs` (MEMORY_PRESSURE's doc). TheTaaJ: `documentation/04-memory.md` (the pressure signal, the pressure-level table row, reclaim's paragraph, the glossary).*

## Why

Round 4's branch night-r5-1 failed `aarch64-swap-test` 4 runs of 4 on a quiet host (`build/repeat/{1..4}/aarch64/swap.log.text` in TheTaaJ-wt-img), while `swap64-test` passed 4 of 4. The first `swapcheck 160` passed; the second, `swapcheck 160 &` with the file service killed under it, did not finish in the 360 s the test waits. After fs's restart (mounted in 74 ms, cleanly), the log has one `[memory] memory short` line (45213 -> 49309 pages sent) and ~118 `[init] looks N ticks late` lines. On x86 the same step sent ~40,000 pages in 5152 ticks. `aarch64-heapswap-test` timed out in its `heapswap pressure 160` step with the same signature (43 `ticks late` lines, ~4100 pages sent per ~20 of them).

## Bugs

1. **swap-restart-1 put reclaim's level and the pressure signal's level apart, and fs's block cache grew by every page reclaim sent to swap.**
   - Evidence. The bisection, each an `aarch64-swap-test` boot on this quiet host (`flock`, `nice -n 19`):

     | Tree | Result | swapcheck 160 (read-back ticks: first, second) | Pages sent by the first's end | `ticks late` |
     |---|---|---|---|---|
     | origin/main 84c2bdd66 (kernel 3b670d7) | pass | 5718, 5583 | 12370-16466 | 4 |
     | night-r5-1 as it is (4 repeat runs) | fail 4 of 4 | 12638, - | 41110 | 110-119 |
     | night-r5-1, reclaim's level back at 2 x reserve (the margin of 859c8d0 alone reverted; the weak handle of 7257023 kept) | pass | 3701, 7013 | 13764 | 3 |

     The margin alone makes it fail; the weak pager handle (Bug 1 of swap-restart-1) is in the passing row. So a run with only the weak handle reverted was not needed, and was not booted; nor was night-r5-1's parent before swap-restart-1 (e9ec2422f), whose only known run is round 4's on a loaded host (swapcheck ended for want of memory: hole B and swap-restart-1's Bug 1).
   - Evidence, the mechanism: a boot of night-r5-1 with a line every 3 s from the kernel (free frames, the reserve, reclaim's want, pages dropped and sent, whether reclaim was held up by its pager, reclaim's runs, the six biggest holders) - a local experiment, not committed. During the first `swapcheck 160`:
     - t=3012: free 4064, swapcheck 31994 frames, fs 3416, 1927 sent;
     - t=15012: free 4081, swapcheck 26776, fs 8609, 7207 sent;
     - t=24612: free 4261, swapcheck 23688, fs 11510, 11420 sent.
     
     Free frames stayed at 3800-4300 the whole time: under the swap level (3 x 1424 = 4272), so reclaim wanted pages, and over the pressure level (2848), so the signal was off. fs's block cache stops growing only on the signal (fs-mount-mem-1, `fs.rs`'s `room`), so it grew - by swapd's writes of the very pages reclaim had sent, about one frame for each page sent: swapcheck shrank by 8306 frames while fs grew by 8094. Reclaim never reached its aim, so it ran after every system call, for good: 191,713 runs by t=3012, 1,407,086 by t=22212 (~6000 a second), with swapd's channel full (`held=true`) in every line. Each of those runs took a page out of swapcheck's mappings (a TLB invalidation), copied it into a STORE the full channel refused, put it back, and swapcheck faulted on it again. Under TCG each invalidation and fault is dear; swapd, which was to empty the channel, waited for the CPU: ~44 pages a second went to swap from t=3012 to t=15012, and timer ticks came late (`[init] looks N ticks late` 59 times in this boot; the first swapcheck ran from about t=900 to t=45300 by the clock, ~445 s, while it counted 12763 ticks for its read back alone). After fs's restart the new fs's cache grew again the same way (2486 frames at t=53412, 8278 at t=87612), 5,800 pages were sent in 340 s, and the test gave up.
     - On x86 under KVM the same thing happened (53480 pages sent by the second swapcheck's start; 102775 by its end, against 57540 with this branch), but invalidations and faults cost little there, so it ended in time.
   - Cause: swap-restart-1 (859c8d0) raised reclaim's level to 3 x reserve and kept the pressure signal at 2 x reserve on purpose ("fs's cache may grow in the new margin, which is the room meant for it"). But a cache in that band is not room kept for a restart: it is filled by swapd's own writes, at the rate reclaim frees frames, so the band is never free and reclaim never stops.
   - Fix (kernel): **one level.** `pressure::low` is now `memory::reclaim_level::short`, free frames under the swap level, the same test reclaim's `wanted` makes. Caches (fs's block cache, its MAP copies, imaged's) give back and stop growing where programs start to swap, as they did before swap-restart-1, when both levels were 2 x reserve. The margin the user chose stays: 3 x reserve, the aim 3 x reserve + 256; a restarted fs's cache also stops at the swap level now, so the whole margin is the room for its start that swap-restart-1 meant. The signal's docs (`pressure.rs`, `ipc.rs`'s `Object::Pressure`, abi's MEMORY_PRESSURE) and `documentation/04-memory.md` say so.
   - What else waits on the signal: memuser and pagecheck take memory until it is ready (now a little sooner: `pagecheck: memory short after 133 MiB` where it was 139 on AArch64, 117-119 where it was 123 on x86), init is more patient with services while it is ready, and fs and imaged give back their caches. No test checks the level's number.
   - Proof, host: `memory::reclaim_level::tests::the_pressure_signal_and_reclaim_start_at_one_level` - at reserves from 0 to 16384 and free counts on both sides of the level, `short` is true exactly where `wanted` is above 0, true at 2 x reserve, false at the level. Three hand mutations, each caught:
     - `short` as `free < reserve * 2` (the old level): 2 tests failed;
     - `short` with `<=`: 2 failed;
     - `wanted` with a level of its own (`free < 3 * reserve`, apart from `short` where the floor applies): 1 failed (the new test).
     Restored: 5 passed. Proof by boots: below.

2. **Reclaim took a swap page out of its mappings before it knew whether the pager's channel would take its STORE.**
   - Evidence: the same instrumented boot: ~6000 reclaims a second, `held=true` in every line (Bug 1's evidence). `take_pages` called `begin_eviction`, unmapped the page from every mapping (TLB invalidations), built a 4 KiB message and copied the page in, and only then found the channel full, ended the eviction "kept", and returned. The program faulted on the page at its next touch to map it again.
   - Cause: the channel's room was learned from the send's refusal.
   - Fix (kernel): `ipc::kernel_can_send` (the queue's own `can_send`, under its lock) and `Paged::can_store`. `take_pages` looks after `begin_eviction` and before the unmap: a full channel ends the eviction "kept" at once and the page stays mapped. The look is deliberately *after* the hand has moved on to a present page, exactly where the refused STORE left it: the order pages go in is unchanged. (A send can still be refused after the look - the queue fills in between - and is then handled as before.)
   - Found on the way: looked at **before** the hand moved (a first version of this fix, booted), the hand waited at the page and evicted strictly in order. swapcheck reads its 160 MiB in order, and found every page gone just before it got there: 48763 pages sent by the first swapcheck's end (16258 with the hand moving on), and read back in 14656 and 24648 ticks (4343 and 9657). It passed, with 290 s of the 360 the second run is given. Not kept.
   - Proof: boots (below). Not host-tested: `take_pages` is in the kernel binary, not the library; the queue's `can_send` has its own host tests (`channel::tests`).

## Tests

All boots under `flock /tmp/taaj-test64.lock nice -n 19 make TARGET`, builds capped (`systemd-run --user --scope -q -p CPUQuota=400% -p IOWeight=50 -p MemoryMax=6G nice -n 15`), on MaK-WSL (AArch64 under TCG, x86 under KVM).

- `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu reclaim_level`: 5 passed; the three mutants above failed 2, 2 and 1; restored, 5 passed.
- `cd kernel/kernel64 && cargo test --lib --target x86_64-unknown-linux-gnu`: **768 passed**, 0 failed, 3 ignored.
- `make kernel-aarch64 user-aarch64 cprogs-aarch64 tfstool-rs iso64 cprogs64`: no Rust warning (only the C test programs' own `print.c` warnings, as before).
- The bisection and experiments (local, not committed; each with the 3-second kernel line), `aarch64-swap-test`:

  | Tree | Result | Read back (ticks) | Pages sent in all | `ticks late` |
  |---|---|---|---|---|
  | origin/main (no line) | pass | 5718, 5583 | 28774 | 4 |
  | night-r5-1 | fail | 12763, - | 51685 by the end | 59 |
  | night-r5-1, reclaim at 2 x reserve | pass | 3701, 7013 | 30185 | 3 |
  | night-r5-1 + one level (Bug 1) + can_store before the hand moves | pass | 14656, 24648 | 96894 | 0 |
  | night-r5-1 + one level only | pass | 4343, 9657 | 37575 | 4 |
  | night-r5-1 + one level + can_store after the hand moves, one step (this branch's but before `begin_eviction`: the hand moved one slot per refusal, not to the next present page) | pass | 7453, 11481 | 41086 | 3 |

- The branch as committed (no kernel line), in this order:

  | # | Target | Result | Read back (ticks: swapcheck 160 first, second; heapswap pressure 160) | Pages sent in all | `ticks late` | pagecheck: memory short after (MiB) |
  |---|---|---|---|---|---|---|
  | 1 | `aarch64-swap-test` | pass | 4987,6562 | 32915 | 5 | 133 |
  | 2 | `swap64-test` | pass | 1529,2158 | 57540 | 0 | 117 |
  | 3 | `aarch64-swap-test` | pass | 5723,9648 | 37022 | 4 | 133 |
  | 4 | `aarch64-heapswap-test` | pass | 4837 | 12378 | 0 |  |
  | 5 | `swap64-test` | pass | 1410,2663 | 57562 | 0 | 119 |
  | 6 | `aarch64-swap-test` | pass | 5834,8116 | 37004 | 3 | 133 |
  | 7 | `heapswap64-test` | pass | 2022 | 24668 | 0 |  |

- Then, the pressure signal having moved: `make aarch64-memmanager-test` and `make memmanager64-test`, the same tree: both pass.

  For comparison, night-r5-1's own logs (TheTaaJ-wt-img): `swap64-test` 2420 and 5152 ticks, 102775 pages sent, pagecheck at 123 MiB; `heapswap64-test` 15967 ticks; `aarch64-swap-test` 12638 ticks and no end, pagecheck at 139 MiB; `aarch64-heapswap-test` did not end.

## Testing note

1. `make aarch64-swap-test` and `make swap64-test`: pass, both swapchecks `every page as written`, fs restarted during the second. The log should have only a few `[init] looks N ticks late` lines (0-4 here; ~118 before).
2. `make aarch64-heapswap-test` and `make heapswap64-test`: pass; `heapswap pressure 160` ends.
3. `make aarch64-memmanager-test` and `make memmanager64-test`: pass. The pressure signal now turns on at the swap level, a little sooner than before: pagecheck's `memory short after N MiB` (in the swap tests) is a few MiB lower.
4. On a loaded host too, if there is time: swap-restart-1's note asked for that, and this branch makes the second swapcheck about as fast as on main.

Automated: `make aarch64-swap-test`, `make swap64-test`, `make aarch64-heapswap-test`, `make heapswap64-test`, `make test64`.
