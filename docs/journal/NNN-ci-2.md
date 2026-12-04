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

None found in the tools themselves; their trial is below.

## How I checked it

- `make repeat PARTS="crash64-test mnt64-test" TIMES=3` (the two parts `test-lessons-2` fixed): the rounds, the report, and the lock taken and let go between rounds.
- The runner with a stand-in test that fails, `NIGHT_TEST_SLEPT=3600`: the run said slept and run again, and the report's line.
- `make test64`.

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
