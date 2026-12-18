# term-fit-1: a kept zoom too big for the window starts smaller (K272)

*MaK-WSL/desktop, 2026-12-18. K272's rest, term-13's "Not done". On `main` (63ee58680). It changes `gui/src/terminal.rs` and `user/src/bin/term.rs`.*

## Why

Most of K272 is in main already: zoom in DejaVu Sans Mono with Ctrl+plus, minus and 0 (term-2, entry 523), the size kept in the settings as `terminal.zoom` (term-13, entry 548), real bold and italic faces loaded from the disk (term-14, entry 549). term-13 left one gap: "a start in a kept vector face that the screen cannot fit". A size kept on a big screen, 48 pixels per em say, is used as it is on a 640x480 screen or in a small window. `refit` keeps at least one cell, so it shows - but as a few columns and rows, the prompt cut, nothing readable, and the user has to know to press Ctrl+minus several times.

## What changed

- **`gui::terminal::fitting(place, face, glyph, max_columns, max_rows)`**: the face to start in when `face` was kept.
  - The bitmap font is returned as it is.
  - A vector size is kept if it leaves at least `FIT_COLUMNS` x `FIT_ROWS` (40 x 10: a prompt and a command on a line, and a few lines of output).
  - If the window is smaller than that in the bitmap font, no more is asked than the bitmap font's grid there: a vector face is never held to more than the default.
  - Otherwise the largest of `ZOOM_SIZES` below the kept size that fits; if none, the bitmap font.
- **`term`**: at start, the kept face goes through `fitting`. When it is changed the log says so: `[term] zoom kept: 48 leaves too little of this window: 20`. The setting itself is not written: it stays the user's choice, for the next start on a bigger screen.
- Only the start is fitted. Ctrl+plus still goes as far as the user asks, since that is a choice made looking at the screen.

## Bugs

None found. My second reading of the diff checked:
- `fitting` measures with `zoomed`, the same function the start then draws with, so what it judges is what is shown;
- the comparison against the bitmap font uses the same place and scale the terminal started with;
- the kept setting is never rewritten by the fit (no `keep_zoom` call on this path).

## Tests

- `gui`'s `cargo test`: 252 pass, one new, `a_kept_size_too_big_for_the_window_starts_smaller`:
  - on 1920x1080 every size of `ZOOM_SIZES` is kept, and the bitmap font too;
  - on 640x480, 48 does not fit; the size chosen is below it and fits 40x10, and the next size up does not;
  - a size that fits is never made smaller;
  - in a 12x3-cell window at scale 1, no more than the bitmap font's grid is asked, and since no vector size is as small as the 5x8 font there, the bitmap font is chosen.
- A mutation (the kept size always used) fails the test.
- `term` builds with clippy (release): the same 18 warnings in term.rs before and after, none in the new lines.

## What is still missing

- Fitting when the display later resizes the window smaller: the resize keeps the face (the user's current choice) and `refit`s it, as before.
- The panes' layout kept across a deliberate restart (term-13's other "Not done").
- Bold and italic for DejaVu Sans's characters and the disk's scripts (term-14's "Not done").

## The goals

Usable by default: a setting carried to a smaller screen never leaves a terminal unreadable, and the user's choice is kept, not overwritten by the machine it last ran on.

## Testing note

The boots: gui64-test and aarch64-gui-test - nothing changes for them: their kept-zoom step (gui-test.sh, term-13) keeps 20, which fits their 1024x768 screen, and then the bitmap font (Ctrl+0), which `fitting` returns as it is - so their lines are as before. By hand: `setting set terminal.zoom 48` on a 640x480 screen (or `-g 640x480`), start a terminal: the log says `zoom kept: 48 leaves too little of this window: N` and the grid is at least 40x10; on a 1920x1080 screen the same setting starts at 48.
