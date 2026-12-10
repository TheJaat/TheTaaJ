# Every match of the search highlighted (term-10)

*MaK-WSL/desktop, 2026-12-10. Stacked on `term-9`. The first half of K274's rest. The other half, links underlined under the pointer, needs hover moves, so it goes on term-8 after desktop-11 is merged.*

## Why

Ctrl+Shift+F (term-2) showed only the match it had found, as a selection. Every editor and browser also shows the others, so the user can see how many there are and where.

## What it is

- **`console::Grid::matches_on(needle, line, found)`** gives each column where the query starts on one line, matched as `find` matches: ASCII letters whatever their case, overlapping matches each counted. It takes no memory (a callback), because the kernel's console uses the crate and has no heap.
- **In `term`:**
  - `Matches::of(grid, view, search)` collects the matches on the rows in sight, while a pane's search bar is open with a query.
  - `Marks` puts them together with the selection. `Mark` is None, Selected (inverted: the selection, or the match found) or Match.
  - `Colours::of` draws a Match dark on yellow. In high contrast there are no colours, so it is inverted, as a selection is.
  - `Shown.selected` now keeps a `Mark` number instead of a bool, so a cell is drawn again when it becomes or stops being a match. The fingerprint of a row drawn whole (beyond ASCII) includes it too.
  - In such rows, a cluster takes the strongest mark of its cells: Selected, then Match.
- **The log line** for a find now ends with `, N in sight`, the matches highlighted with it.
- `docs/terminal.md`: the search paragraph.

## Bugs

None found.

## How I checked it

- `console`'s host tests: 36 pass. The new `every_match_on_a_line_term_10` checks any case, overlapping matches, a line with none, a line past the end, and an empty query.
- `term` builds for x86_64 and AArch64.
- `kernel64/scripts/gui-test.sh`: the existing find of "printf" must now log `, N in sight` with N at least 1.
- **Boot tests: for the night:** `gui64-test` and `aarch64-gui-test`. The search's screendump would show the highlighting; the check reads the log.

## For the coordinator

- K274: left are the links underlined under the pointer (on term-8, with desktop-11's hover moves) and a boot test of Ctrl+click.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `console`'s host tests: 36 pass. The new `every_match_on_a_line_term_10` checks any case, overlapping matches, a line with none, a line past the end, and an empty query.
- `term` builds for x86_64 and AArch64.
- `kernel64/scripts/gui-test.sh`: the existing find of "printf" must now log `, N in sight` with N at least 1.
- **Boot tests: for the night:** `gui64-test` and `aarch64-gui-test`. The search's screendump would show the highlighting; the check reads the log.
