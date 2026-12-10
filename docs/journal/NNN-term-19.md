# The text wrapped again when the terminal's width changes (term-19)

*MaK-WSL/desktop (Track B), 2026-12-11, in the night of development only (the user: no night test). Stacked on `edit-7`, which it continues directly. It changes:*
- *`console` (a new `reflow` module, row wrap marks, `LAYOUT` 0x5447_0004);*
- *`term` (selections kept, one re-wrap a batch);*
- *TheKernel's `gui-test.sh`;*
- *`docs/terminal.md`.*

*The coordinator chose it after edit-7 as the biggest missing daily-use item in my lanes ("anything a user hits daily in term or shell that's still missing"). K45, job control, is bigger but waits for J57 (mailbox 127). Searched first: nothing on any branch.*

## Why

Resizing a terminal window, or splitting a pane, cut every line at the new width: what no longer fit across was hidden, and widening again never joined what had wrapped. A long command or a compiler's message became unreadable after a resize. VTE's terminals (GNOME's) and kitty wrap the text again; this does too.

## What it is

- **Wrap marks:** a row that a long line filled and went on from is marked (`Grid::wrapped`). The mark holds the row's cells of text plus one, which is fewer than the row's width when a wide character did not fit at its end. A history line's header carries `reflow::CONTINUES`.
  - The marks move with scrolling and with the alternate screen.
  - Erasing a row to its end (EL) clears its mark. Clearing the screen (ED 2/3) ends the history's last line.
  - `keep_line` keeps a wrapped row's blanks: they are text in the middle of its line.
- **`Grid::resize` to a new width on the main screen** wraps everything again (`reflow`):
  - **the history**, in place (`History::rewrap`). A narrower width goes backwards from the newest line and a wider one forwards from the oldest, so nothing is written over before it is read; each logical line is copied to the scratch space first. If the new rows do not fit (1000 rows, 192K words), the oldest lines are dropped.
  - **the screen**, through the scratch space: its logical lines, with the history's last one if it goes on onto the screen, are cut at the new width.
    - Rows above the cursor that no longer fit go into the history, and blank lines below the cursor give way first.
    - The cursor stays on the same character, or as far past its line's text as it was. The rows up to it go on, so the line stays one.
  - A wide character never parts from its tail, and accents stay with their letters: cells are copied as they are, marks' entries included.
- **The alternate screen** is cut, as before: it is a full-screen program's, which draws it again.
- **The cost is bounded:**
  - no memory is taken (the kernel's console uses this crate too): the scratch space is the alternate screen's copy of the main one, unused while the main screen is shown;
  - the history is walked a few times and the screen once, both fixed in size;
  - measured worst case, a full history of 319-cell lines narrowed and widened: 0.5-1.1 ms (`cost::reflow_cost`, release, host).
  - **One re-wrap a batch:** `term` takes the last size asked in each batch of events and resizes once, before drawing, instead of once per `Resize` event.
- **Selections are kept:** `Grid::spot(line, column)` gives a point's logical line (counted from the cursor's) and its cell in that line, and `Grid::place(spot)` finds it after the re-wrap.
  - `term`'s `Pane::resize_keeping_selection` keeps the selection's ends that way and moves the view to show its start.
  - Before, every resize dropped the selection and the view.
- **Layout:** the grid's layout changed (the wrap marks, and the history header's flag), so `LAYOUT` is 0x5447_0004. A terminal restarted after a crash with an older grid starts blank, as term-17 did.
- **Docs:** `docs/terminal.md` has a section on it.

## Bugs

None found in the code that was there.

These came up while writing it, and were fixed before the push:
- **The history's last line lost its "goes on" mark when wrapped again.**
  - **Evidence:** the full-history test's newest line did not come back whole after narrowing and widening.
  - **Cause:** the row-cutting marks a line's last row as ending.
  - **Fix:** `write_line`'s `goes_on`.
- **The blanks a wide character leaves at a row's end were taken as text.**
  - **Evidence:** "ab中文" gained spaces on each round trip.
  - **Fix:** the wrap mark holds the row's text length.
- **The cursor after a prompt's blank, at a width where the blank started a new row, split the line in two.**
  - **Evidence:** "prompt> ls" became "prompt>" and " ls".
  - **Fix:** the rows up to the cursor are marked as going on.
- **Two existing tests described the old cutting,** and were rewritten for the new behaviour: `a_smaller_grid_keeps_the_cursors_line_in_view`, and `a_bigger_grid_joins_what_it_had_wrapped` (was `..._shows_blanks_where_nothing_was`).

## How I checked it

- `cargo test` in `console/`: 44 (6 new in `reflow::tests`, 2 rewritten):
  - **`narrowing_and_widening_keep_every_line_whole`:** 60 lines of 3-130 characters and a prompt, through 33, 7, 120, 12, 80, 79 and 81 columns. Every logical line is the same text each time, the cursor is still 8 cells into the prompt's line, and typing goes on there.
  - **`the_cursor_stays_on_its_character`:** the cursor on the second row of a wrapped line, through five sizes.
  - **`a_wide_character_never_parts_and_marks_stay`:** 中 and 文 at a 3-column edge, é with its combining accent kept, and joined again at 10.
  - **`a_selection_kept_by_spots_stays_on_its_characters`:** three points (on screen, in the history, below) found on the same characters after four resizes.
  - **`a_full_history_narrowed_to_one_column_is_bounded_and_whole`:** 1200 lines of 319 cells narrowed to one column, then widened. The history stays sound and within bounds, and the newest line comes back whole.
  - **`the_alternate_screen_is_cut_not_wrapped_and_erasing_ends_a_wrap`.**
  - **`cost::reflow_cost`** (ignored, run by hand): the times above.
- `gfx` 17, `gui` 187 + 4, `lineedit` 49 + 62, `speech` 19: unchanged.
- `term` built for x86_64 and AArch64, with no warnings.
- **Boot check, written now and run on the next test night:** `gui-test`'s second terminal, dragged to 39x15, must log `now 39x15, its text wrapped again`. `bash -n` passes.
- **Boot tests: for the night:** `gui-test`, `boot64-test`'s terminal.

## Not done

- **The main screen while the alternate one is shown** is not wrapped again on a resize then; it comes back cut, as before.
- **The history's oldest lines** dropped when a narrow width does not fit them are gone, also when the window widens again.

## For the coordinator

- Merge after `edit-7`. TheKernel: `term-19` (gui-test), on `lineedit-words`'s 16de2f5.
- `console::LAYOUT` changes: a crashed terminal's kept text from before the merge comes back blank, once.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `console/`: 44 (6 new in `reflow::tests`, 2 rewritten):
  - **`narrowing_and_widening_keep_every_line_whole`:** 60 lines of 3-130 characters and a prompt, through 33, 7, 120, 12, 80, 79 and 81 columns. Every logical line is the same text each time, the cursor is still 8 cells into the prompt's line, and typing goes on there.
  - **`the_cursor_stays_on_its_character`:** the cursor on the second row of a wrapped line, through five sizes.
  - **`a_wide_character_never_parts_and_marks_stay`:** 中 and 文 at a 3-column edge, é with its combining accent kept, and joined again at 10.
  - **`a_selection_kept_by_spots_stays_on_its_characters`:** three points (on screen, in the history, below) found on the same characters after four resizes.
  - **`a_full_history_narrowed_to_one_column_is_bounded_and_whole`:** 1200 lines of 319 cells narrowed to one column, then widened. The history stays sound and within bounds, and the newest line comes back whole.
  - **`the_alternate_screen_is_cut_not_wrapped_and_erasing_ends_a_wrap`.**
  - **`cost::reflow_cost`** (ignored, run by hand): the times above.
- `gfx` 17, `gui` 187 + 4, `lineedit` 49 + 62, `speech` 19: unchanged.
- `term` built for x86_64 and AArch64, with no warnings.
- **Boot check, written now and run on the next test night:** `gui-test`'s second terminal, dragged to 39x15, must log `now 39x15, its text wrapped again`. `bash -n` passes.
- **Boot tests: for the night:** `gui-test`, `boot64-test`'s terminal.
