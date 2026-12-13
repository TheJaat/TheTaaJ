# A split's halves resized, by keys and by dragging (term-11)

*MaK-WSL/desktop (Track B), 2026-12-10. Stacked on `term-8` (merged in, never rebased). The last of K271: term-3 and term-4 listed "resizing a split's halves" under Not done. Only `gui::terminal`, `term` and `gui-test.sh` change. `display.rs` is Track F's, so it is read here, not changed.*

## Why

Since term-3, a split always gave each half exactly half. A shell beside an editor, or a log under a prompt, often wants more of the window on one side. Every other terminal with splits lets the line move.

## What it is

- **`gui::terminal::Node::Split` has a `share`**, the first half's per cent of the part:
  - `SHARE_EVEN` (50) when split;
  - kept to 1-99 when moved.
- **Every pane keeps a least size**: `PANE_COLUMNS_MIN` (8) columns and `PANE_ROWS_MIN` (2) rows of cells, with the pad round them.
  - `arrange` keeps every pane at its least, however deep the splits go. A part's least is its panes' least summed along the split, and the larger across it.
  - A share stored past that limit (a smaller window since, or a crash's kept shape) is still held to it.
  - When the part is too small for both halves, the line does not move, and the old even split is used. No pane is ever 0 columns (`refit` also gives at least one).
- **`Arranged::splits`**, one `Divider` per split of the tab shown. Splits are numbered in order, each before its halves'. A `Divider` holds:
  - the split's part and its line;
  - the first half's least and most size in pixels;
  - `share_for(size)`, the share for a size kept in range, and the size it gives;
  - `near(x, y, grab)`.
- **`Node::set_share(split, share)`** and **`Node::split_of(pane, below)`**. `split_of` finds the innermost split holding the pane whose halves are beside each other (`below` false) or one below the other: the line nearest the pane that way.
- **The kept shape** (a crashed terminal's tabs, term-4):
  - an even split is written as before (`B`, `U`);
  - a moved one in lower case with its share after it (`b`, `u`, then a byte);
  - a shape written before term-11 still reads, and a share of 0 or 100 is refused.
  - The shape is compared whole, share included, so a moved line is saved like a split (`kept_shape`).
- **`term`**:
  - **Alt+Shift and an arrow** moves the line nearest the pane with the keys that way. The step is a twentieth of the part, a cell at least. It logs `[term] window W: split S moved to N of L pixels (P%)`; at the limit it logs `split S at its end: each pane keeps 8 columns and 2 rows`.
  - **A press within a pad of a line** (where no cell is) takes the line, and the drag moves it. It is laid out again only when the line moves a pixel. The release logs `split S dragged to N of L pixels`.
  - Each pane's grid is resized (`relayout`), so its program gets the new size as on a window resize.
- `docs/terminal.md`: a row in the tabs-and-panes table.

### Why Alt+Shift, not Ctrl+Alt+Shift

The coordinator asked to check the display's chords first.
- `display.rs`'s `held` compares Ctrl and Alt exactly, but ignores Shift.
- Ctrl+Alt+Shift+Left and Right are the display's "carry the window to the next desk" (K233), so they never reach a window.
- The display matches Alt alone only with Tab, F4 and F7-F10, never with an arrow, so Alt+Shift with an arrow reaches the terminal.
- Windows Terminal uses the same keys for resizing panes.

A host test of the display's matching would mean changing Track F's file, so the night's `gui-test` checks it instead: the keys must reach `term`.

## Bugs

1. **A drag to the limit stopped a pixel short.** Found by the new host test before the first commit.
   - Evidence: `share_for(5000)` on a 984-pixel part, whose most is 876, gave 875.
   - Cause: the size became a whole per cent (89), and `split_at` took the floor of 984 × 89 / 100 = 875.76.
   - Fix: `split_at` rounds as `share_for` does, so a size made a share and back is within half a per cent.
   - Proof:
     - the test asserts the size `share_for` reports is the one `arrange` gives, and that it is within a per cent of the limit;
     - a Python check of Right then Left, over parts of 300-2000 pixels and cells of 6-16, comes back to the middle in every case where the line is not held at a limit.

## How I checked it

- `gui`'s host tests: 169 pass. Three are new:
  - `a_splits_line_moves_and_every_pane_keeps_its_least`:
    - `split_of` for a pane in each half and either way;
    - a quarter share;
    - drags past both ends, kept to 8 columns (`pane` gives exactly `PANE_COLUMNS_MIN`) with nothing lost to rounding;
    - a stored 99% held to two rows;
    - nested splits leaving room for both inner panes;
    - a part too small to move in;
    - a split that does not exist.
  - `a_moved_split_is_kept_as_bytes_and_an_even_one_as_before`: the old form unchanged, the new form read back, and shares of 0 and 100 and a missing share refused.
  - `a_line_is_grabbed_near_it`.
- `term` builds for x86_64 and AArch64.
- `kernel64/scripts/gui-test.sh` (TheKernel), after term-9's steps, in tab 2 (pane 1 beside pane 2):
  - `alt-shift-right` and `alt-shift-left` must each log `split 0 moved to` once;
  - Left must put the line back at the even split's size;
  - `alt-shift-up` finds no line across pane 1 and must log nothing (the count is exactly 2).
- **Boot tests: for the night:** `gui64-test` and `aarch64-gui-test`.

## Not done

- **A boot check of the drag.** The line's place on the screen depends on where the window and the split land. `near` and `share_for` are tested on the host.
- **The pointer's shape over a line** (a resize arrow): the display has no per-window pointer shapes for a window's inside.
- **The share kept across a restart of the terminal by choice** (not a crash): no settings file for the terminal yet, as term-2 noted for the zoom.

## For the coordinator

- K271 is now built in full.
- Merge after `term-8`: it holds term-8 and everything under it.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `gui`'s host tests: 169 pass. Three are new:
  - `a_splits_line_moves_and_every_pane_keeps_its_least`:
    - `split_of` for a pane in each half and either way;
    - a quarter share;
    - drags past both ends, kept to 8 columns (`pane` gives exactly `PANE_COLUMNS_MIN`) with nothing lost to rounding;
    - a stored 99% held to two rows;
    - nested splits leaving room for both inner panes;
    - a part too small to move in;
    - a split that does not exist.
  - `a_moved_split_is_kept_as_bytes_and_an_even_one_as_before`: the old form unchanged, the new form read back, and shares of 0 and 100 and a missing share refused.
  - `a_line_is_grabbed_near_it`.
- `term` builds for x86_64 and AArch64.
- `kernel64/scripts/gui-test.sh` (TheKernel), after term-9's steps, in tab 2 (pane 1 beside pane 2):
  - `alt-shift-right` and `alt-shift-left` must each log `split 0 moved to` once;
  - Left must put the line back at the even split's size;
  - `alt-shift-up` finds no line across pane 1 and must log nothing (the count is exactly 2).
- **Boot tests: for the night:** `gui64-test` and `aarch64-gui-test`.
