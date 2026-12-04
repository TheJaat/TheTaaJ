# Flaky parts found before the night does, and a night that slept

*Journal entry #NNN · J95, in a branch (`ci-2`) stacked on `services-7`. Written on TheJat-WSL/ci, the night of 2026-12-04, the user asleep. With it, why K203 and K208 wait (their rows in Era 13 and 16).*

## Why

- **The night of 2026-12-04 lost ten hours to a host asleep.** The machine slept in the middle of `crypto-1`'s run. Every boot then waiting for a line failed when it woke; the retry failed on what was still running; and the runner waited an hour for a fix to a failure that was not one. Nothing in the runner could tell.
- **J95 asks that no part be flaky**: each part run many times, and each that ever fails fixed, or its limits measured again. Until now a flaky part was found by a night: one retry, a "(failed once: flaky?)" in the report, and the next night maybe the same. Entry 326 counted six such parts in one night.

## What it is

- **`make repeat PARTS="..." TIMES=N`** (`tools/repeat.py`):
  - the shared builds once, then the parts TIMES rounds over, all of them at once (TEST_JOBS at a time, as `make test64` runs them - the load is part of what makes a part flaky);
  - each round under the machine's test64 lock, so a night test waiting for it gets its turn between two rounds;
  - a part that failed: its FAIL lines, and that round's logs (in `build/repeat/ROUND/`, before the next round writes over them);
  - `build/repeat/report.md`: each part's runs, failures, rate and first failure, the worst first.

  `PARTS=all` is every part of test64.
- **The night runner notices a run it slept through.** The wall clock jumps over a sleep and the monotonic one does not (in WSL, the guest's monotonic clock stops with the host). A run in which they part by more than a minute is said - `night-test: the machine slept N min during this run - run again whole, not counted` - its logs are kept, and it is run again whole, up to three times. It is not counted as a failure, and is not the retry of one. The morning's report says how long the machine slept. `NIGHT_TEST_SLEPT=SECONDS` makes a stand-in run seem to have slept, to try it.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Which parts run in a round | All the given parts at once, TEST_JOBS at a time | One part alone, many times: most of the night's flaky parts pass alone (K98's check, 6 of 6 alone), so that would find nothing |
| The lock | Taken for a round, let go between | Held for all the rounds: a night test would wait hours |
| Telling a sleep | Wall clock against monotonic clock, over the whole run | Watching the boots' logs for a jump: each script would need it, and a run that slept between two parts would pass unseen and still be wrong |
| A run that slept | Run again whole, not counted | Its failures retried: the retry runs only what failed, and a sleep in the middle of a run can have spoiled what passed too |

## Bugs

Two in the runner's sleep check, found by trying it with its stand-in (below):

- **`NIGHT_TEST_SLEPT` made every run seem to sleep, not the first.** The stand-in was keyed on "not a retry", so each run again also "slept", and a branch was run four times (SLEPT_AGAIN's three, and the first). It is keyed on the branch's first run now, as its description always said.
- **A slept run was counted.** The report's line said slept runs were "not counted as failures", but `test()` had already counted each in the night's runs and failures: "4 runs: 0 passed, 4 failed" for one branch. A slept run is taken off again, and the report says how many there were: "slept 2 min 30 s during 1 run, run again and not counted above".
- And "1 runs".

## How I checked it

- `make repeat PARTS="thread64-test aarch64-thread-test" TIMES=3`, on a quiet machine after the night's queue was done: the shared builds once, three rounds under the test64 lock (35 s each), and `build/repeat/report.md`. Both parts passed all three. These are the parts the night's K98 check failed in, under a whole test64's load (services-7's first try, and crypto-1's and test-lessons-2's before it): the check is the load's, and MaK-WSL's `test-day-fixes` (on `shell-1`) has its fix - the server's time charged when its client changes, and a bound of 270 ms.
- The runner with a stand-in test (`NIGHT_TEST`), its own queue and output (`NIGHT_OUT`), `NIGHT_TEST_SLEPT=150`:
  - a stand-in that fails: before the fix, three slept runs and "4 runs: 0 passed, 4 failed"; after it, one slept run, run again, "1 run: 0 passed, 1 failed", and "slept 2 min 30 s during 1 run";
  - one that passes: one run, passed, nothing about sleep.
- `make test64` (the night's run).

## Not done

- **Fifty rounds of every part**, as J95 says: an hour a round. It is for nights with nothing queued; the parts the nights call flaky first.
- **K203** (the network service on a pool of threads) and **K208** (every program's memory swappable), looked at again tonight and left, each for a reason written in its row. K203: nothing measured shows the service is the limit. K208: it changes every program's memory, and is to be decided with the user.

## Testing note

Start: in a checkout, after `make test64`'s builds.

| Type | You should see |
|---|---|
| `make repeat PARTS="crash64-test" TIMES=2` | `repeat: round 1/2: all 1 passed (N s)`, the same for round 2, then the table: `crash64-test`, 2 runs, 0 failed |
| `make repeat` | `usage: make repeat PARTS="PART ..." TIMES=N ...` |

Automated: none of its own. It is the tool the parts are checked with.
