# Six items' rows made true: K238's four formats, K235's and K169's entry numbers, J99's, K251's and K108's steps (rows-2)

*Journal entry #NNN · TheJat-WSL, 2026-12-18. On full-1218-fix-1 (96e0168f8). docs/items only.*

## Why

A row in docs/items is where a reader looks first for where an item stands. Six rows had fallen behind what the journal records:

| Row | What it said | What the journal says |
|---|---|---|
| K238 | only its lane | FLAC, Opus, Vorbis and MP3 are played and fuzzed: entries 722, 878, 879, 880 |
| K235 | `https-roots-1` and `browse-gzip-1` with no entry | entries 898 and 900 |
| K169 | "journal NNN-rv-tests-1" | merged as entry 864 |
| J99 | its first branch, as a plan | `pkgfs-1` is entry 357, and `pkgfs-hash` (entry 755) followed |
| K251 | steps 0 and 1 | MaK-WSL took a call's switches apart on `ipc-fast-1`: `sched-11`, entry 685 |
| K108 | "next users-2, users-3, users-4" | all four were merged (entries 839, 841, 840, 852), and `k267-users-1` (861) |

## What changed

The six rows' status columns:
- **K238:** "four of five formats done", each with who and the entry, and **left: AAC**.
- **K235, K169:** the entry numbers.
- **J99:** its two entries. **Left:** the shell's own view of `/system` (MaK-WSL's `shell.rs`; `/system/bin` is not in it yet, checked).
- **K251:** sched-11's step.
- **K108:** its four steps with their entries. It is not marked done: no entry says K108 is finished.

No row is marked done here.

## Bugs

None: these rows were behind, not wrong. Each number written was checked against its entry's first line (title, branch and who), and K238's "fuzzed" against entries 722, 878 and 880.

## Testing note

- **How the rows were found:** for each of K238, K235, K169, J99, K251, K108 and K212, every journal entry naming the item was compared with the numbers its row cites. Titles told the steps from passing mentions. K212's row was left: its entries 924-934 are MaK-WSL's, and the row is theirs to keep.
- `python3 -I tools/ready-check.py`: ready.
