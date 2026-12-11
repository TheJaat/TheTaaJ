# A race hunt over the kill points (k82-hunt-1, K82)

*Journal entry #NNN · MaK-WSL/devices, 2026-12-11, Track C. Stacked on `k82-kill-2` (TheTaaJ ac5ccef86, TheKernel 96a35e2), which is stacked on `k22-a64-tx-1`: merge those two first.*

## Why

k82-kill-2 gave `kill64-test` a random crash point a night: set d, with its seed printed. One seed a night finds a rare bad kill point only slowly. K82's last leftover was a hunt over many seeds. The coordinator's conditions:
- keep it small;
- it must refuse to run without the test lock;
- its scratch copies are cleaned, and kept in `~/scratch-taaj`, not `/tmp`.

## What changed

- **`kill-test.sh` (TheKernel): `KILL_PARTS`,** which PCs to boot. The default is all six, so `make kill64-test` and test64 are unchanged. The net and "both" PCs, their downloads and their checks each run only when named. The last line names the PCs that ran.
- **`tools/kill-hunt.sh [ROUNDS]` (new):**
  - **Rounds:** one round per seed, random ones or `SEEDS="..."` to repeat. `PARTS` picks the disk PCs (default all four disks, not the network ones).
  - **The lock:** each round is `flock -w 3600 /tmp/taaj-test64.lock env KILL_SEED=S KILL_PARTS=... nice -n 19 make kill64-test`. A round that couldn't have the lock within the hour, or whose build failed (no `kill-test:` line), stops the hunt. It never boots without the lock.
  - **Results:** `HUNT_DIR` defaults to `~/scratch-taaj/kill-hunt`. `summary.txt` gets one line per round: the seed, the write it crashed at, then "passed" or the first `FAIL:` line. A failing round's make output, logs and disk copies are kept in `seed-S/`.
  - **Clean-up:** after every round its 16 MiB disk copies (`build/kill64.log.disk.*`) are deleted.
  - Not part of test64.

## How I checked it

- `sh -n` passes on kill-test.sh, and `bash -n` on kill-hunt.sh.
- No boot: the hunt is a night tool, run when asked. Run first in the night, `tools/kill-hunt.sh 2` (two rounds, about as long as two `kill64-test` runs) is enough to see that it works.
- The default `kill64-test` path is unchanged: `KILL_PARTS` is unset, so every `part` test is true.

## Bugs

None found in this step.

## Testing note

- To run: `tools/kill-hunt.sh 20` (20 seeds), or `SEEDS="1234 999" tools/kill-hunt.sh` to repeat two. Results are in `~/scratch-taaj/kill-hunt/summary.txt`.
- A failing seed's logs are in `seed-S/`. `KILL_SEED=S make kill64-test` repeats it as one ordinary run.
- **"not run - the test lock was not free within an hour"** means something else held `/tmp/taaj-test64.lock` the whole hour, a night test say. The hunt stops there and runs no round without the lock.
