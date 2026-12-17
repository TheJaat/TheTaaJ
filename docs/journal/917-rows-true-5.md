# Rows that say what is built: J114, J101, K262 (rows-true-5)

*Journal entry #917 · TheJat-WSL, the night of 2026-12-17. On `k181-a64-1`. Only docs/items and docs/lanes.md; TheKernel unchanged.*

## Why

The user tests each milestone by hand against its items' rows. Three rows in my lanes still said nothing of what had been built, because their journals were written on branches that didn't have the row. snap-1 and snap-3 said so ("J114's row lives on `spawn-1`'s README table").

## What changed

| Item | Milestone | Was | Now |
|---|---|---|---|
| J114 (snapshots and clones) | M5 | the item alone | **Built:** snap-1 (entry 472), snap-2 (805), snap-3 (806), and update-2's snapshot before an update. M5's manual test runs today. Left: writing in a clone on the machine, watches told of a roll back, when a snapshot was taken. Stays in `taajfs`'s lane. |
| J101 (a repository) | M3 | the item alone | **Done (entry 798, `repo-1`).** Its journal's "Not done" list is kept in the row: key rotation (TUF's roles), several repositories, resumed downloads, removing what the index no longer lists. Out of `crypto`'s lane. |
| K262 (a debugger) | M4 | the item alone | **Step 1 built:** the host's gdb and LLDB through `debugserver` (entries 460, 462, 519), on both CPUs. Step 2 (LLDB on TheTaaJ itself) not started. Stays in `ci`'s lane. |

J118's row was already true: only growing an encrypted volume is left. That's the next branch, `grow-crypt-1`.

## Testing note

**Checked:** each claim against its journal (the checks repo-1 makes, the tests lldb-1 ran on each CPU). `tools/lanes-check.py`: 137 open items, every one in a lane.
