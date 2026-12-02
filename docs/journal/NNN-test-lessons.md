# What 2026-12-01's night tests taught: half the time was waste

*Journal entry #NNN · a tooling step, MaK-WSL/sched, 2026-12-01. The night test of the 17 overnight branches (entries 250-268), measured; each cause of lost time found and fixed in `tools/night-test.py`, a new `tools/ready-check.py`, `tools/testing-notes.py`, `fuzz/Cargo.lock` and rule 17. The user's order the same evening: "we have not to repeat the mistakes. we have to learn from the tests everyday... Find out the bottleneck, using first principle."*

## Where the time went

Three runs of `tools/night-test.py --merge --wait 90`, 02:00 to about 19:00: 17 branches merged as entries 250-268, plus `term-first-keys` and `ab-test-slots`, two fixes made during the day. Measured from the 42 logs in `~/.cache/taaj-night/logs/20261201-*`: their `[mm:ss]` stamps and the `night-test: CPU` line at the end of each.

| What | Runs | Wall time | Note |
|---|---|---|---|
| Full `make test64`, nothing rebuilt | 20 | 495 min, mean 25 | 1.2-2.5 CPU-hours each: about 2 min of builds, then the tests |
| Full `make test64` that compiled LLVM again | 4 | 344 min (53, 105, 116, 69) | 10-25 CPU-hours each; **about 245 min more than four normal runs** |
| `make test64-again` (only the parts that failed) | 18 | 36 min, mean 2 | cheap: the retry of entry 149 works |
| Waiting for a fix | 9 fixes | 73 min | |

Of about 14.6 hours, roughly:
- **4 h: LLVM compiled again, for nothing** (below, bug 1).
- **1.6 h: full runs that failed on things a check of seconds finds** (bugs 2-5).
- **1.3 h: a known flaky part failing twice in a row**, so the runner waited for a "fix" and ran everything again: `aarch64-gui-test` (the greeting race, fixed the same day by `term-first-keys`), `aarch64-bigmem-test` (K?-blk-stall, bug 7), `ab64-test` and `uefi-menu64-test` (the boot slots, fixed by `ab-test-slots`).
- **1 h: waiting** for fixes, most of them for the above.

So about half the day was not testing anything new. The floor of one full run is its slowest parts, run side by side: `boot64-uefi-test` (mean 738 s over the day), `install64-test` (656), `fsbench64-test` (621), `virtio-modern64-test` (597), `boot64-test` (591), `aarch64-conformance-test` (564). The whole run keeps about 5 of the 16 CPUs busy on average (1.2-2.5 CPU-hours in 25 minutes).

## Bugs

**1. LLVM was compiled again from nothing, four times, with nothing of LLVM's changed.**
- **Evidence:** `sched-under-load` 53 min (9.9 CPU-hours), `sched-contexts` 105 min (22.5), `sched-posix` 116 min (24.5), `term-first-keys` 69 min (13.5), against 25 min (2 CPU-hours) for the others. In `term-first-keys-1.log` the tests start at 49:09; in `desktop-rest-1.log` at 02:18.
- **Cause:** the runner checks the branch out, then merges main in. `term-first-keys` was cut at entry 252; main had since added to `libc/include/signal.h` and `semaphore.h` (`sched-posix`, entry 253). The checkout wrote the branch's older `signal.h`, and the merge wrote main's back - the same content the last build had used, but with a new time. `tools/build-llvm.py` compiles an object again when anything its `-MD` list names is newer than it, and nearly all of LLVM includes `signal.h`. Both LLVMs (x86_64 and AArch64) were compiled again.
- **Fix:** `keep_times` in `tools/night-test.py`: before a branch is prepared, each tracked file's blob and time are noted (TheTaaJ's and TheKernel's); afterwards, a file whose blob is the same as before gets its old time back. A file git really changed keeps its new time. The same for any branch in any order: no need to remember to merge main into a branch before its turn (what I did by hand for 12 branches that day).
- **Proof:** in a scratch repository, a branch from before a change to `signal.h`, checked out and main merged in: `signal.h` has main's content again, git gave it a new time, `keep_times` gave the old one back, `git status` clean. The other way, a checkout that really changed `signal.h`: its new time stays (0 files kept). On a real night: the report's line "N files rewritten with the same content keep their time".

**2. A missing `// SAFETY:` comment was found after 25 minutes.** `devices-audio`'s driver had seven `unsafe` blocks under one shared comment; `unsafe-check`, one part of `make test64`, failed at the end of the run, and again on the retry.
- **Fix:** `tools/ready-check.py --full` runs `make unsafe-check` before `make test64` (under the test64 lock: it builds with clippy). A branch not ready waits for its fix after a minute or two.

**3. A `Cargo.lock` the build had to write.** `devices-audio` gave the `devices` crate a new dependency (`hda`); libc's build wrote `libc/Cargo.lock`, the test passed, and `merge-item.py` refused the tree as "not clean". The runner went on to the next branch; `devices-audio` needed a run of its own later.
- **Fix:** `ready-check.py` asks every tracked `Cargo.lock` (27 of them, with TheKernel's) `cargo metadata --locked --offline` - an error instead of writing the file - in about a second. And after a passed test the runner looks at the tracked files: any the build changed, and the branch waits for its fix ("passed, but the tree changed").
- **Also found by it:** `fuzz/Cargo.lock` on main was not in step either (`console`, `fileserver` and others have new path dependencies since K189). `make fuzz` would have written it; `make test64` never builds `fuzz/`, so no test saw it. Brought up to date here.

**4. Another branch's leftovers made a passed branch "not clean".** `desktop-rest` passed; `merge-item.py` found `?? hda/` - `devices-audio`'s crate, whose `target/` stayed after the checkout because the `.gitignore` that covered it is only on that branch.
- **Fix:** after the checkout, `git clean -fd` in TheTaaJ, TheKernel and TheBootloader: what is neither tracked nor ignored goes. Ignored files (`build/`, the crates' `target/`) stay: they are the build being reused. No `-ff`: a nested repository is left alone.

**5. A journal entry with no "Testing note".** `desktop-rest` passed again; `merge-item.py` stopped in `tools/testing-notes.py` with a bare `IndexError` traceback: the entry (nothing built, only why) had no `## Testing note`.
- **Fix:** `ready-check.py` checks the one unnumbered entry has `## Testing note` and `## Bugs`; `testing-notes.py` now says which entry has no note, instead of a traceback.

**6. Branches passed over had to be run again by hand.** A branch `merge-item.py` refused (3, 4, 5) was left, and the queue went on; the queue file was read once, at the start. Twice I started a second runner for them, the second once the first had ended.
- **Fix:** a branch of ours refused at its merge waits for its fix (`--wait`), as a failed one does - the heads read again first, since the runner's own push of the merge moved them. And the queue is read again before each branch: a branch added while the night runs is tested in it.

**7. K?-blk-stall is not fixed.** Entry 250 gave the watched services priority -3, on the cause it argued, and said plainly it could not reproduce the stall. On 2026-12-01, with that change on main:
- **Evidence:** `aarch64-bigmem-test` alone, under the test lock, nothing else running, three times each: `devices-audio` failed 1 of 3, main at entry 264 failed 1 of 3 (each failure with two `[init] blk has not answered for 2 s`). In the night tests it failed in five runs.
- **Done:** the item is open again in `docs/lanes.md`, first in the sched lane, with these numbers. The lesson: a fix that was never seen to work does not close an item - it stays open, with "not reproduced", until a failure is seen and then not seen.
- **Perhaps the same:** `aarch64-thread-test` failed once (`ab-test-slots`' run): the kernel's boot self-test, "threads did not run on every CPU" - left `{0, 1, 3}`, right `{0, 1, 2, 3}`: CPU 2 ran none of the spinning threads within 200 ticks. A CPU that runs nothing for 2 s would explain both.

**8. Its own night test: `tcp64-test` and `e1000-64-tcp-test` failed on every run here.** This branch's night test on 2026-12-02, main at entry 282, failed both twice, the retry included: "timesync did not set the clock from the time server (K156)".
- **Evidence:** the logs said `timesync: the clock is now 2030-01-02 03:05:14 UTC ... stratum 1` and `03:05:12`. timesync worked.
- **Cause:** the check accepted only `03:04:[0-5][0-9]`. `ntp-host.py`'s clock starts at 03:04:05 when the server starts, before the machine boots, so timesync had to ask within 55 s of that. Here the boot and the steps before it took 67-69 s every time, also in the retry with nothing else running: not load, a limit too tight for this machine. It came with K156 (TheJat-WSL's `network` lane, entry 281), and passed on the machine it was written on.
- **Fix:** TheKernel's `tcp-test.sh` accepts the ten minutes after the server started (`03:04` to `03:13`), for both the timesync line and the clock's. 2030 still cannot happen by chance, and the upper limit is generous, as the timing rules ask.
- **Proof:** the new pattern matches both failed logs, and refuses 2029 and 03:14. Then this branch's night test.
- **For TheJat-WSL:** their test, changed here only in its window. Its `said` lines are as they were.

Also seen in the same run, and passed on its retry: `aarch64-gui-test`, "the terminal was not asked to resize twice by keys (K127): 984x648" - once, under the full run's load.

**9. My own check held back a branch that had passed.** Try 2 of this branch's night test passed (four parts only on their retry), and the runner then said "passed, but the tree changed: `ootloader`".
- **Cause:** `changed_by_build` read `git status --porcelain` through the runner's `git()`, which strips its output. The first line's leading space went with it, so ` M bootloader` became `M bootloader`, and `line[3:]` gave `ootloader` - not `bootloader`, which is left out on purpose (every build bumps TheBootloader's `revision.h`).
- **Fix:** the status read as it is, unstripped.
- **Proof:** `changed_by_build()` on the night tree as that test left it (TheBootloader changed, nothing else): it found nothing. Before the fix: `ootloader`.
- **Lesson:** a new check is tested on the state it will meet - a tree after a real build - not only on a clean one.

Also seen in try 2, each passed on its retry: `aarch64-tcc-test` and `aarch64-libmake-test` (`[init] fs has not answered for 4 s`, while tcc compiled and while make read the C library's sources - new since main's changes of the night before, and a likely relative of K?-blk-stall), `aarch64-test` (the boot self-test's "interrupts masked for 35 ms: no tick arrived"), `usb64-test` ("usb was not given the xHCI controller's registers").

## How I checked it

- `keep_times`: the two scratch-repository cases above (Bug 1's proof).
- `ready-check.py` on this branch: about 0.7 s; before the fuzz lock was brought up to date it named `fuzz/Cargo.lock` and the missing entry; after, only what is still to write.
- `tools/night-test.py` parses; its new paths are tried on the next real night (the first night's report says what each did): a rehearsal needs `TheTaaJ-night`, which the day's last run was using.
- PROOF

## What is still missing

- **K?-blk-stall** (bug 7): the next step of the sched lane, to be reproduced alone and then found.
- **Making the slowest parts shorter.** A full run cannot be shorter than its longest part (`boot64-uefi-test`, about 12 minutes); with about 5 of 16 CPUs busy, the run is bound by those parts, not by the CPUs. Measured per part and per phase next (the agreed speed ideas of 2026-11-26), before anything is changed.
- **The same `keep_times` for a session's own tree**: switching branches there rewrites files the same way. `tools/build-llvm.py` could compare contents itself, not times.

## Testing note

Nothing to boot. `python3 tools/ready-check.py` in a branch says what would stop its night test (about a second); `flock /tmp/taaj-test64.lock python3 tools/ready-check.py --full` adds `unsafe-check`. On a night test, the report shows "**not ready** (ready-check)" for a branch it stops, "**passed, but the tree changed**" for one whose build changed a tracked file, and the runner's output says how many files kept their time.
