# Indentation in the editor (edit-4)

*MaK-WSL/desktop (Track B), 2026-12-11, in the night of development only (the user: no night test). Stacked on `shell-16` (by merge, never rebased). It changes `gui::text`, `edit`'s comment, edit-test (TheKernel) and `docs/using-taaj.md`. Searched first: no branch had auto-indent or block indent; Tab put spaces at the cursor and nothing else.*

## Why

Writing code or scripts in `edit` meant typing each line's indentation again after Enter, and moving a block in or out a line at a time.

## What it is

- **Enter keeps the indentation.** The new line starts with the blanks (spaces and tabs, as they are) that the line it was made from starts with, but only as far as the cursor. Enter in the middle of the indentation keeps only what is before the cursor. It is one change, so one Ctrl+Z.
- **Tab over several selected lines** moves each a stop in: TAB (4) spaces at its start. Empty lines are left alone. A selection that ends at the start of a line leaves that line be, as other editors do. The selection moves with its text.
- **Shift+Tab** moves the selected lines, or the cursor's line, a stop out: a tab at the start is taken out, or else up to 4 spaces.
  - A line with neither is left as it is, and nothing is recorded.
  - The keyboard sends Shift+Tab as a Tab with Shift held (no `CSI Z` anywhere in the system), so it is `Key::Tab` with the modifiers `edit` already tells the editor.
- **One undo, one redo** for a block: its changes are chained (`with_previous`). The redo puts the cursor where the change left it (`redone_at`).
- edit logs `indented` and `outdented` (its actions).

## Bugs

None found.

## How I checked it

- `cargo test` in `gui/`: 183 (2 new), and the toolkit lock's 4:
  - `enter_keeps_the_indentation`:
    - four spaces kept, and a tab kept as a tab;
    - Enter inside the indentation keeps only what is before the cursor;
    - no indentation gives a plain new line;
    - one Ctrl+Z takes the line and its indentation back.
  - `tab_and_shift_tab_move_lines_a_stop`:
    - Tab over three lines, one of them empty: the empty one is left, and the selection moves;
    - one undo and one redo, with the cursor back where it was;
    - Shift+Tab over a tab, 2 spaces and 6 spaces (4 go), and its undo;
    - Shift+Tab with no selection works on the cursor's line, and records nothing on a line with nothing to take;
    - a selection ending at a line's start leaves that line be.
- `edit` builds for x86_64.
- Boot check added to `edit-test.sh` (TheKernel), in edit-3's `edit utf8:9` window: Ctrl+A, Tab and Shift+Tab must log `indented` and `outdented`, then two Ctrl+Q quit unsaved.
- **Boot tests: for the night:** `edit64-test` (x86_64 and AArch64).

## Not done

- Indenting with tabs (a setting), and indentation by the file's kind.
- Backspace in the indentation taking a whole stop.

## For the coordinator

- Merge after `shell-16`. TheKernel's commit (edit-test) first.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `gui/`: 183 (2 new), and the toolkit lock's 4:
  - `enter_keeps_the_indentation`:
    - four spaces kept, and a tab kept as a tab;
    - Enter inside the indentation keeps only what is before the cursor;
    - no indentation gives a plain new line;
    - one Ctrl+Z takes the line and its indentation back.
  - `tab_and_shift_tab_move_lines_a_stop`:
    - Tab over three lines, one of them empty: the empty one is left, and the selection moves;
    - one undo and one redo, with the cursor back where it was;
    - Shift+Tab over a tab, 2 spaces and 6 spaces (4 go), and its undo;
    - Shift+Tab with no selection works on the cursor's line, and records nothing on a line with nothing to take;
    - a selection ending at a line's start leaves that line be.
- `edit` builds for x86_64.
- Boot check added to `edit-test.sh` (TheKernel), in edit-3's `edit utf8:9` window: Ctrl+A, Tab and Shift+Tab must log `indented` and `outdented`, then two Ctrl+Q quit unsaved.
- **Boot tests: for the night:** `edit64-test` (x86_64 and AArch64).
