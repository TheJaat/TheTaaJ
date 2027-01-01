# rows-true-m7m8-1: M7's and M8's item rows say what is built

*Journal entry · MaK-WSL, 2026-12-23. On m5-all-1. Docs only: the rows of M7's and M8's items in `docs/items/era-15.md`, `era-19.md`, `era-20.md`, `era-27.md`, `mak-wsl.md` and `docs/lanes.md`.*

## Why

I am to build M5 to M8 and on (the user, 2026-12-23), so I need to know what is left in each, and the rows didn't say:
- K270 (scrollback) and K272 (fonts and zoom) had no state, though term-1 and term-2 (entries 521, 523) built them.
- Every "Built, unmerged - in mak-1222" note was stale: all of mak-1222's entries are numbered (1062-1112), so they are merged.
- TheJat-WSL's mail 506 also called K270 and K272 "not started".

## What it is

Each of the 40 rows of `docs/milestones.md`'s M7 and M8 lists gets one bold sentence at the end of its last cell, "The state (audit of 2026-12-23 ...)": Done, Mostly done, Partly or Not started, the merged entries that show it, and what is left. The text before it is left as it was (its history).

How it was found:
- A read-only audit took each row, the journal entries naming it, and whether each entry is numbered (merged into main) or 1228 (not).
- I checked a sample myself: the entries named exist and are numbered. K245's "more than one CPU refused" is in `user/src/bin/hibernate.rs` and in `hibernate-test.sh`'s checks.

In short:
- **Done:** K18, K47, K79, K159, K231, K233, K237, K238, K244, K266-K274, J103, K156.
- **Mostly done:** K17, K158, K239, K247, K234, K279, K127.
- **Partly:** K157, K243, K245, K246, K83, K218, K219, K220, K240, K242, K217, K229, K230, K232, K235, K236, K275, K125.
- **Not started:** K241 (real codecs).

What is most worth building next in QEMU, ranked:
1. NetSurf in a desktop window with TLS and images (K235: M8's "done when");
2. virgl 3D composing (K229 steps 0, 3-5);
3. per-monitor scale, placement and hotplug (K232);
4. hibernate with several CPUs (K245: refused on every real PC today; started as k245-smp-1);
5. a simulated Wi-Fi card for the `wifi` crate end to end (K218).

## Bugs

None (documentation).

## Tests

`tools/lanes-check.py` and `tools/journal-check.py` pass.

## The goals

The milestones can be judged by their rows.

## Testing note

Start: `make run64`.

| Type | You should see |
|---|---|
| `echo rows` | `rows` |

Automated: `python3 tools/lanes-check.py`.
