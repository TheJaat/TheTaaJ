# K?-blk-stall measured: gone since K91, and a fix that made no difference

*Journal entry #NNN · MaK-WSL/sched, 2026-12-02. K?-blk-stall, reopened by entry 283, measured on main as it is now; a kernel change tried, measured, and left out; the night runner's ready-check timed from when it holds the lock. A negative result, written down so that nobody tries the same idea again without these numbers.*

## The idea

`aarch64-bigmem-test` failed about one run in three on main at entry 264, alone on a quiet machine (entry 283, bug 7): `[init] blk has not answered for 2 s` while bigmem ran. What bigmem does then: it maps 1 GiB, touches 64 MiB of it, and unmaps it; later 60 threads with 8 MiB stacks end.

The kernel then unmapped page by page, and flushed each page's translation with `tlbi vaae1is` - for all 262144 pages of the 1 GiB, mapped or not. That instruction is broadcast to every CPU, and QEMU (TCG) stops every virtual CPU for each one. 262144 of them could hold all four CPUs for seconds: blk could not run, and could not answer.

## What changed before I measured

Overnight, `memory`'s K91 (TheJat-WSL, 2 MiB pages) rewrote the unmapping as `unmap_range`. It flushes only pages that were mapped, and a 2 MiB page with one flush. That was most of the idea's fix already. What was left was a flush per mapped page: 16384 for bigmem's 64 MiB, if they are 4 KiB pages.

## The change tried

TheKernel branch `blk-stall` (not merged): `mmu::flush_all()` for both architectures (`tlbi vmalle1is` on AArch64, CR3 reloaded on x86), and a `Flushes` helper in `unmap_range`: one flush per page for the first 32, then one flush of everything at the end.

## What was measured

`aarch64-bigmem-test`, each run under the test64 lock, main's TheKernel (`ad43729`, entry 282) against the branch (`6174db2`). Every "has not answered" in the boot's log counted. Times measured inside the lock, after the kernel was built.

| | main (entry 282) | with the change |
|---|---|---|
| Alone, quiet machine | 0 stalls in 4 runs; 87, 46, 37 s | 0 stalls in 9 runs; 55, then 31-35 s |
| Beside 12 busy loops, with `aarch64-tcc-test` too | 0 stalls in 3 runs; 552, 485, 471 s | **1 stall** in 3 runs (`serial`, while `bigobj` ran); 497, 483, 472 s |

- **K?-blk-stall is not seen on main any more:** 0 of 7 runs, where entry 264's main failed 2 of 6. If it still failed one run in three, 7 clean runs in a row would happen about 6% of the time. So likely gone, with K91; not proven.
- **The change made no measured difference:** no fewer stalls (one more, under load), and the same times (37 and about 34 s alone, within the noise; 471-552 and 472-497 s under load).

## Decision

The kernel change is **left out**. A change with no measured effect is not merged on an argument alone: entry 250's priority change was, and K?-blk-stall was still there (entry 283, bug 7). The idea is not wrong - a broadcast per page costs more than one flush past a few dozen pages - but here, after K91, it did not show.

K?-blk-stall stays open, marked "not seen since K91, watched": closed if the night tests until 2026-12-09 have no `blk has not answered`.

## Bugs

**1. My first timing counted the wait for the lock.** The first version of the proof script started the clock before `flock`: main's first run "took 2792 s" - the 45 minutes a night test held the lock. The script was stopped and run again, with the clock started inside the lock. The stall counts of the first run were right; only that run's time was thrown away.

**2. The night runner's ready-check time had the same mistake.** The night test of 2026-12-02 reported "ready-checks 8 min 57 s" for two checks of about a minute: `ready_check` timed `flock ... python3 tools/ready-check.py --full` whole, and my measurements held the lock meanwhile.
- **Fix:** the runner takes the lock itself (`fcntl.flock`, the same lock as `flock(1)`), and the time is counted from when it is held.
- **Proof:** with the lock held by `flock` for 3 s, the Python side waited 2.7 s and counted only its own 0.5 s.

**3. A fix to the runner itself is not in a runner already running.** Entry 283's bug 9 was fixed and pushed while the runner ran; the runner had loaded its code at its start, so its next try failed the same way - 26 minutes lost. The runner was stopped (it was waiting for a fix, nothing lost there) and started again with the fixed code. A runner fix needs a runner restart; noted here, and in `docs/testing-notes.md` by this entry's testing note.

## What is still missing

- **K?-watchdog-under-load** (new, in the sched lane): under load a service misses init's watchdog on either kernel - `serial` here, `fs` in entry 283's night test. The limit counts the host's seconds; an emulated machine the host does not run for 2 s cannot answer in them. Next: see whether the machine itself stood still, and give the limit the machine's own time.
- K?-blk-stall closed after a week of clean night tests, or reopened with the log that shows it.

## How I checked it

The two tables above (scratch scripts, run under the test64 lock in MaK-WSL/sched's tree). The runner's change: the lock check above; this branch's night test. PROOF

## Testing note

Nothing to boot. Running the night runner: after changing `tools/night-test.py`, stop the runner and start it again - a running runner keeps the code it started with. Its report's "ready-checks" time now counts only the checks, not the wait for the test64 lock.
