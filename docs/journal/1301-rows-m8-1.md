# Rows that say what is merged: K217, K229, K232, K233, K234, K279, K127 (rows-m8-1)

*Journal entry · TheJat-WSL, 2026-12-24. On k269-margins-1 (0b8e07a27). Only docs/items/era-15.md and era-19.md; TheKernel unchanged.*

## Why

The user tests each milestone by hand against its items' rows. In seven M8 rows the notes still called work "Built, unmerged - in mak-1222", "unmerged" or "journal NNN-...", although full-1222 merged all of it (entries 1051-1148). The audit of 2026-12-23 (build/m8-audit.md) added a "The state" line at each row's end saying the older notes were stale, but left the notes themselves as they were. So a row said "unmerged" and "merged" at once.

## What changed

Each branch the notes name now gives its merged entry, found by its journal's file name in docs/journal:

| Item | Branches, with their entries |
|---|---|
| K217 | edid-1 1073, edid-2 1074 |
| K229 | k229-design-1 1105, k229-1 1106, k229-2 1109 |
| K232 | k232-design-1 1146 |
| K233 | many-windows-1 1075, many-windows-2 1076 |
| K234 | layouts-2 1078, layout-shown-1 1080 |
| K279 | chooser-session-2 1110, chooser-admin-1 1112 |
| K127 | access-keys-1 1077, bounce-mouse-keys-1 (`input-2`) 1079 |

- "Built, unmerged" is now "Built and merged".
- The audit's line no longer calls the notes stale. It says that the notes give each branch's entry.
- No "Left" was changed, and no item is marked Done: what is left in each is the user's call when testing.

## Bugs

None found.

## Testing note

Not booted (docs only).

- Each entry number was checked against the file name `docs/journal/NNNN-BRANCH.md` (`ls docs/journal | grep -E "^[0-9]+-BRANCH\.md$"`). `input-2` has no journal of its own; its work is bounce-mouse-keys-1's, 1079.
- A scan of the seven rows finds no "unmerged" left.
- `tools/journal-check.py` and `tools/ready-check.py`: ready.
