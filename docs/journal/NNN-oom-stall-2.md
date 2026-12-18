# K?-oom-stall closed by the night logs: no gap of a second during the memory tests since oom-stall-1 (oom-stall-2)

## Why

K?-oom-stall (`blk-stall-2`, 2026-12-10): while libc-test's four memory tests used up memory, CPU 0 took no tick for seconds. That was 536 of AArch64 conformance's 537 gaps of 1 s or more in 38 night boots, and 5 of them were long enough for init to stop `blk`.

`oom-stall-1` (entry 446) found the cause and fixed it. libc-test's `t_vmfill` maps up to 64 GiB `PROT_NONE` again and again, and the page-table walks went through every 4 KiB page of it under `IrqLock`s, one of them the global frame lock. Walks now skip absent tables. `long-unmap-1` to `-4` (entries 447, 448, 945, 946) bounded the walks of large *touched* ranges too.

Entry 446's proof was left to a night experiment: count the gaps, main against the branch. The experiment was never written down, and the lane row still lists the item as open next to "cause found and fixed". This entry does the count from the night runner's kept logs, and finds the item closed.

## What changed

No code. The count, from `~/.cache/taaj-night/logs` (40 runs, 2026-12-03 to 2026-12-12; nothing newer is kept on MaK-WSL). Every `[clock] CPU 0 had no tick for N ms` line in each `conformance/aarch64.log` and `x86_64.log` was counted.

**AArch64 conformance, gaps of 1 s or more per boot:**

| Runs | Branches | Gaps of 1 s or more, per boot | Longest gap |
|---|---|---|---|
| Before the fix: 2026-12-03 to 2026-12-11, 38 boots | boot-3, sched-5, sched-yield-2..7, shell-1..4b, whole-paths-1, arch-k205/k207, boot-4, trace-read-1, night-checks-1/2, desktop-2/3, night-b1, night-b3 | 0 to 53; 27 of 38 boots had at least one | 6320 ms (night-checks-2) |
| With the fix: 2026-12-12, 12 boots | night-b2 (it holds oom-stall-1, entry 446), then night-b4 to night-b8 (run after night-b2's merge into main, 12:07) and wake-lost-1 | 0 in 10 boots, 1 in 2 | 1220 ms |

**Where the two remaining gaps fell.** Neither was during the memory tests:
- night-b5-2, log line 65 of 1647: during the boot's self-test, between "a thread that never yields was preempted" and "200 threads spawned and reaped", before any program runs. **This one was the host:** `tools/stall-scan.py` finds 14 other logs of the same run with a gap of 1 s or more within 3 minutes of it, and 5 unasked stops of `blk` in that run, each with 13 to 24 other machines silent at the same time. Many machines silent at once is the host not running them (`blk-stall-2`'s rule), not this machine's kernel.
- night-b7-1, log line 331 of 1646: while `functional_pthread_cancel` ran into its timeout and was killed. It was not a memory test.
- Both logs were written in the same night run (20261212-172938), in boots 4 hours apart. night-b7-1's gap has no other machine silent near it, so it is this machine's, but it is the only one, and outside the memory tests.

**x86_64 conformance**, for comparison: before, up to 66 gaps of 0.3 s or more and a 1430 ms longest. With the fix, 0 gaps of 0.3 s in 11 of 12 boots, and one of 410 ms.

**Which batches hold the fix:**
- night-b1 to night-b8 are no longer on origin, so `git branch --contains` cannot answer for them.
- night-b2 is known from its merge commit (656febcd1, "night-b2, entries 388-464"), which holds entry 446.
- night-b4 to night-b8 ran after that merge into main. night-b1 and night-b3 ran before it.
- The before/after line follows that split exactly: b1 and b3 had 19, 8 and 36 gaps; b2 and everything after it had 0, 0, 0, 0, 0, 0, 0, 1, 1, 0, 0, 0.

## Bugs

- **The proof of a fix was left unrecorded for 8 days** (entry 446's "the night experiment", never written down), and the lane row kept the item open beside "cause found and fixed".
  - Evidence: no journal after entry 446 mentions the experiment's result. `git grep -l stall-scan docs/journal` lists only the entries that built or used the tool, not a result for this item.
  - Cause: the night experiment was given to nobody after the night test moved to TheJat-WSL.
  - Fix: this entry, and the row wording proposed below.
  - Proof: the tables above.

## Tests

- The counts are reproducible. In `~/.cache/taaj-night/logs`, for each `*/*/conformance/aarch64.log`:

  ```
  grep -aoE "CPU 0 had no tick for [0-9]+ ms" LOG | awk '$7>=1000' | wc -l
  ```

- `tools/stall-scan.py --since 20261212` reads the same logs for init's unasked stops. It finds 5, all in the run of 20261212-172938, none during conformance. Three were in night-b5-2 (`bigmem big`, `swapcheck 160`, `with programs make`), one in night-b7-1 (`swapcheck 160`) and one in night-b5-1 (`pagecheck`). Each had 13 to 24 other logs silent within 3 minutes: the host, not K?-oom-stall.
- journal-check and lanes-check pass.

## What is still missing

- **The row.** K?-oom-stall's row in `docs/lanes.md` (sched) should read closed. Row edits wait for the user's say (the rows audits, `rows-true-mak-1/2`), so it is left as it is, and TheJat-WSL's morning report lists it. The wording proposed:

  > **Closed by `oom-stall-1` (entry 446), proved by `oom-stall-2`:** AArch64 conformance's gaps of 1 s or more went from 0-53 a boot (27 of 38 boots, up to 6.3 s) to none during the memory tests in 12 boots after night-b2 (2026-12-12).

- **The two 1.22 s gaps that are left are other items.**
  - night-b5-2's gap was the host (above).
  - night-b7-1's, during the pthread_cancel timeout, is the machine's own: one gap in 12 boots, outside the memory tests. It is not an item yet. If later logs show it again, it is one, in the sched lane.
- **No log newer than 2026-12-12 is kept here.** The night runs since 2026-12-17 are TheJat-WSL's. A count on their logs, for the same lines during conformance, would extend this proof past long-unmap-3/4 (entries 945, 946).

## The goals

A machine that keeps running while one program uses up memory. A security property as well: before entry 446, any program could stop the machine's clock by mapping a large `PROT_NONE` range again and again.

## Testing note

No boot needed for this entry: it adds no code. For the night: in `aarch64-conformance-test` and `conformance64-test`, count `[clock] CPU 0 had no tick for N ms` lines of 1 s or more while libc-test's four memory tests run (`malloc-brk-fail`, `malloc-oom`, `pthread_create-oom`, `setenv-oom`; their `t_vmfill`/`t_memfill` map and touch what they can). Expected: none. Any gap there is a regression of `oom-stall-1` or `long-unmap-1..4`. `tools/stall-scan.py --since YYYYMMDD` on the kept logs finds init's unasked stops, if any.
