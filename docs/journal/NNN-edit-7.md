# Lines moved and copied with Alt (edit-7)

*MaK-WSL/desktop (Track B), 2026-12-11, in the night of development only (the user: no night test). Stacked on `lineedit-words`, which it continues directly. It changes `gui::text` and `docs/using-taaj.md`. Searched first: nothing on any branch.*

## Why

Moving a line meant cutting it and pasting it, and copying one meant a copy, a move and a paste. Other editors do both with Alt and the arrows.

## What it is

- `Editor` keeps Alt from `set_modifiers` (`protocol::ALT`), as it keeps Shift and Control. The keyboard already sends Alt with the arrows (ESC [ 1 ; 3 A), and the decoder reads them as the arrows (lineedit-words kept the key's number).
- **Alt+Up / Alt+Down** move the cursor's line, or the lines the selection touches, one place up or down.
  - The line they pass goes round to the other side.
  - The cursor and the selection go with the lines.
  - At the first or last line, nothing happens.
  - A selection that ends at a line's start leaves that line out, as Tab does (edit-4's `indented_lines`).
  - It is one change: the lines' text taken out and put back in the new order, one Ctrl+Z, and a redo puts the cursor with the lines.
- **Alt+Shift+Down** copies the lines below them, with the cursor and the selection on the copy. **Alt+Shift+Up** copies them the same way, leaving the cursor on the first. One Ctrl+Z each.
- An Alt arrow is not a cursor move, so it keeps the selection where a plain arrow would drop it.

## Bugs

None found.

## How I checked it

- `cargo test` in `gui/`: 187 (1 new), and the toolkit lock's 4. `alt_moves_and_duplicates_lines` checks:
  - **one line:** moved down, to the end and no further; undo and redo, with the cursor;
  - **two selected lines:** moved up to the top and no further, the selection kept;
  - a selection ending at a line's start;
  - **copies:** with Down and with Up, one undo each; two selected lines copied with the copy selected;
  - **a one-line file:** moves do nothing and leave it unmodified.
- `edit` built for x86_64, with no warnings.
- **Boot tests: for the night:** `edit64-test` (its steps are unchanged; no Alt arrows).

## Not done

- Nothing of this item.

## For the coordinator

- Merge after `lineedit-words`. No TheKernel commit.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `gui/`: 187 (1 new), and the toolkit lock's 4. `alt_moves_and_duplicates_lines` checks:
  - **one line:** moved down, to the end and no further; undo and redo, with the cursor;
  - **two selected lines:** moved up to the top and no further, the selection kept;
  - a selection ending at a line's start;
  - **copies:** with Down and with Up, one undo each; two selected lines copied with the copy selected;
  - **a one-line file:** moves do nothing and leave it unmodified.
- `edit` built for x86_64, with no warnings.
- **Boot tests: for the night:** `edit64-test` (its steps are unchanged; no Alt arrows).
