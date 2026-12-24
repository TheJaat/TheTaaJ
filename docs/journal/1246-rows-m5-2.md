# rows-m5-2: six of the M5 stack's journal entries brought in (m5-all-1 has their code, not their entries); K208's and J115's rows brought up to m5-all-1

*Journal entry · TheJat-WSL, 2026-12-23. On k285-1 (f634f6e37), which is on m5-all-1 (28dbc1869). Docs only, with no code change. TheKernel and TheBootloader as on k285-1.*

## Why

Before building M5's leftovers I checked each M5 item against m5-all-1: its rows, its journal entries and its log. Two kinds of gap turned up, and neither is code:

- **Six branches' journal entries are not on m5-all-1.** Their code is. Each of these branches got one more commit, "its journal entry", after m5-all-1 had taken the rest of the branch:

  | Branch | Its entry's commit | The entry |
  |---|---|---|
  | k208-zero-1 | 60f456603 | the kernel's half: a swap object's pages never stored are the kernel's zeros |
  | supply-limit-1 | ad0cb76e5 | a pager's answer refused at the maker's limit ends its toucher |
  | swapd-port-1 | 626f3a6e3 | swapd waits on a port: 256 heap sessions, not 90 |
  | swapd-hostile-1 | a2adeea6e | swap 2: swapd makes the channels it reads from |
  | swapd-keep-1 | af7f2e77f | swapd never forgets a page it could not write |
  | evict-race-1 | 10e989899 | an eviction freed a frame that a mapping made meanwhile still mapped |

  Merged as it is, m5-all-1 would number its entries without these six. The work would be on main with no record of its bugs and tests, and no testing notes for M5's manual test to name.

- **Two rows say less than m5-all-1 holds.**
  - K208's row still said "Step 1, opt-in, in progress", with the kernel's half and the default left. m5-all-1 has both and more.
  - J115's row stopped at j115-10. m5-all-1 has j115-11, j115-12 and j115-13.

## What changed

- `docs/journal/`: the six entries, each taken unchanged from its branch's commit above (`git checkout COMMIT -- FILE`).
- `docs/items/era-16.md`, **K208**: what m5-all-1 built is named, branch by branch, with the default (`swap-default-1`). The row says "Built". What is left is in rows of its own:
  - services with no `uses`, and programs given no names: K286's second step;
  - a cap per program: K290;
  - a full disk: K288;
  - swapd's copy of a discarded page: K291.
  
  That K208 is not finished is said too: clang under TCG is still not measured.
- `docs/items/era-14.md`, **J115**: j115-11, -12 and -13 named, with what each did. j115-13's own "Not done" is added to the row's Left.

## The audit

Every M5 item, as m5-all-1 has it (28dbc1869):

| Item | On m5-all-1 | Left |
|---|---|---|
| J109, J111, J112, J113, J116, J117, J118, J74, J75, J76, J77 | Done | J116's and J117's "for later" only |
| J114 | Built; M5's manual test runs | "not asked for": promoting a clone, a clone's writes and quotas, mnt's `.clones` |
| J115 | j115-1 to j115-13 | the gap to ext4 (measurement-led); j115-13's Not done |
| J78 | the disk's half | reads served while a commit is written: fs on several threads |
| J79 | read-only sharing | pages filled as they are touched, mappings past 4 MiB, shared writable mappings |
| K87, K88, K89, K201, E5 | Done (K201's rest not built, by decision) | - |
| K208 | Built, by default (this entry's row) | K286 step 2, K288, K290, K291 |
| K285 | k285-1 (on this branch's base) | Bluetooth keyboards when they merge |
| K286 | k286-1 | k286-2 |
| K288 | half (swapd-safe-1) | pages given back to their memory on a full disk |
| K290 | - | after K286 |
| K291 | k291-1 | swapd's copy of a discarded page |

J78's and J79's rests are big. fs on several threads would change the M5 stack's core, and shared writable mappings would change the kernel's pager. M5's "Done when" does not name either. They are for the user to place: in M5, or after it.

## Bugs

1. **m5-all-1 would have merged six branches without their journal entries.**
   - Evidence: `git rev-list origin/m5-all-1..origin/BRANCH` is one commit for each branch above, "its journal entry", which adds only `docs/journal/` and the branch's name with the three letters. None of the six files is on m5-all-1.
   - Cause: each entry was committed after m5-all-1 had merged the branch's code.
   - Fix: the six files, taken unchanged.
   - Proof: `python3 tools/journal-check.py` counts 30 unnumbered entries, each its own with its testing note: m5-all-1's 22, k285-1's, this one, and the six.

## Tests

- `python3 tools/journal-check.py`; `python3 tools/ready-check.py`; `python3 tools/lanes-check.py`.
- Each brought entry compared with its commit: `git diff COMMIT -- FILE` is empty for all six.

## Not done

- J78's and J79's rests (above): not built, for the user to place.
- K286's second step, K288, K290 and K291's rest: not built by this branch.

## The goals

The record matches the code: what merges says what it is and how it was tested.

## Testing note

Nothing to test by hand: docs only. Read K208's row in `docs/items/era-16.md` and J115's in `docs/items/era-14.md`, and check that the six entries above are in `docs/journal/`. The boots of the work those entries record are m5-all-1's own, and MaK-WSL is running them.
