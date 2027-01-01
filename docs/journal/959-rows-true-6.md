# Rows that say what is built: J57, K106, K109, K184, K180 (rows-true-6)

*Journal entry #959 · TheJat-WSL, 2026-12-17. On main (85e38ce33). Only docs/items and docs/lanes.md; TheKernel unchanged.*

## Why

The user tests each milestone by hand against its items' rows. After full-1217's merge (entries 889-936), five rows in my lanes still said nothing of what had been built: "After K105", "After K108", "Entry 100's exec is spawn-and-wait". To find them, a script listed every open item in my lanes that three or more journal entries name but whose row cites no entry. It flagged nine rows; these five are plainly out of date. The other four (K251, K108, J99, K169) need a closer read, so they are left for a later pass.

## What changed

| Item | Was | Now |
|---|---|---|
| J57 (exec without the go-between) | "Entry 100's exec is spawn-and-wait" | **Built, one part left:** exec keeps the pid (MaK-WSL's j57-1 to -5, entries 397-401; the debugger, 403), so signals reach the new program, and libc's `exec*` hands on every descriptor not marked close-on-exec (`hand_down` in libc/src/spawn.rs). Left: the console's keyboard as standard input (EPERM, as with `posix_spawn`, entry 401). |
| K106 (signed programs) | "After K105" | **Built:** entries 851, 889, 892, 909. Left: the packages, repository, update and image test scripts' own disks; programs a user builds; a release key (K107, K250). |
| K109 (whole-disk encryption) | "After K108. ..." | **Built:** entries 842, 843 (crypt-root64-test). Left: three points from 843's Not done. |
| K184 (encryption in TaajFS) | "With Era 14's version 7; ..." | **Built:** entries 802-804, 842-843, 890, 891, 918. Left: six points from those entries' Not done lists. |
| K180 (ours takes over) | step 1 named, no entry | step 1's entry number, 921, added. |

Their lane notes in docs/lanes.md say the same in one line each. No item is marked Done: each still has work its entries name. Which of it the user counts toward an item is the user's call when testing.

## Bugs

None found.

## Testing note

- Each claim was checked against its entries' text: J57's against entries 397-401 and 403, and against `hand_down` in libc/src/spawn.rs.
- `tools/lanes-check.py`: every open item is in one lane.
- `tools/ready-check.py`: ready.
