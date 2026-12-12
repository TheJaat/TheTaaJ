# K228 step 0 can start: the tap device is ready on TheJat-WSL (a note in the work list)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-10. On `lanes-1` (where K228's row is): merge after it.*

## What was asked

The coordinator relayed TheJat-WSL's mailbox 16: "K228 step 0 is ready - the tap device `taaj0` exists (persistent, owned by user thejat, made by the user), so measuring beside a Linux guest can run there. Note it in K228's row/journal for when that step comes; network measurements are night work."

## What was done

- K228's row in `docs/items/era-13.md`: step 0 (MaK-WSL/sched's) now says it is ready to start. It names where (TheJat-WSL, tap `taaj0`, owned by `thejat`, made by the user) and when (at night).
- Nothing else. `docs/lanes.md`'s K228 line is in the `network` lane's table (TheJat-WSL's), and is left as it is (rule 6).

## Earlier work

`git log --all -S'K228'` found: lanes-1 (the row), net-rings-1 (step 1, K210, TheJat-WSL's), and the mailbox. Nobody has done step 0.

## Bugs

None.

## The goals

No code. The step itself keeps K228's rule: never at the cost of the microkernel's goals.

## Testing note

Documentation only: no tests. When step 0 runs, it runs at night on TheJat-WSL (QEMU with `-netdev tap,ifname=taaj0`, beside a Linux guest on the same card).
