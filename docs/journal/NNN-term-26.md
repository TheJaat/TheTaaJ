# Tab stops, the soft reset, and search across wide characters (term-26)

*Journal entry #NNN · MaK-WSL/desktop, 2026-12-18. On `term-25` (c4b7d4736) with `term-find-wrap-1` (1235163a0) merged in: both change `console/src/lib.rs`, in different places, and git merged them without a conflict. K269 (the terminal's control codes) and K274 (search): what term-25's and term-find-wrap-1's journals left as not done.*

## Why

term-25 made tabs move over text instead of writing spaces, but the stops were fixed at every 8 columns. It left three sequences out:
- `ESC H` (HTS): sets a tab stop at the cursor;
- `CSI g` (TBC): clears it, or `CSI 3 g` every stop;
- `CSI ! p` (DECSTR, the soft reset).

Programs that lay out columns with their own stops - `tabs`, some curses programs, tests of terminals such as vttest - set them with HTS after clearing them all. On TheTaaJ that sequence did nothing, so their columns came out at 8s. A program that ends by sending the soft reset (several do, to leave the terminal as they found it) left insert mode or a scrolling region behind.

term-find-wrap-1 made the search follow wrapped lines, but a wide character - CJK, most emoji, shown since K117 - takes two cells, and the second was read as a space. So "日本" was never found: the search compared 本 with that space. Its journal named the gap.

## What changed

All in `console/src/lib.rs`, except one line in term:

- **Tab stops:**
  - **The record:** `Grid::stops`, a bit per column of the widest screen (MAX_COLUMNS, 320: five words). It is in the grid itself, not on a heap, because the kernel's console uses this crate too.
  - **Setting and clearing:** `ESC H` sets the stop at the cursor; a cursor about to wrap, past the last column, sets it at the last. `CSI g` and `CSI 0 g` clear the one at the cursor; `CSI 3 g` clears every one. Other numbers clear nothing, as in xterm.
  - **Back to every 8:** `new`, `reset` and a full reset (`ESC c`) give a stop every 8 columns. A screen made wider gives its new columns the same; the columns it had keep what was set. A narrower one keeps the stops past its edge, which come back if it widens: they are the program's settings, not text.
  - **Moving to them:** `\t` and `CSI I` go to the next stop, or to the last column if there is none further on, as a VT100 does. `CSI Z` goes to the stop before the cursor, or to the first column if there is none. The scan for a stop moves forward or back as it goes, so a whole `CSI 9999 I` is at most one pass over the width.
- **The layout:** LAYOUT is now 10 (0x5447_000A), with the stops at the grid's end. A grid kept by an older terminal is not adopted, so after this is installed a restarted terminal starts with an empty screen once - what every layout change has done since term-7.
- **The soft reset (`CSI ! p`):** done as xterm does it.
  - Insert mode off, the cursor shown, wrapping on, the keypad and cursor keys in their normal forms.
  - The pen plain, the scrolling region the whole screen, the saved cursor at home.
  - What is on the screen, which screen is shown, the mouse's modes and the tab stops are kept.
  - It is the one sequence with an intermediate byte that a grid acts on. The others - the cursor's shape, `CSI n SP q`, among them - still change nothing; a test now says so.
- **Search across wide characters:**
  - `line_cell` reads a cell for the search: its character, or None for a wide character's second cell.
  - `match_at` steps over that second cell and returns how many cells a match covers: "日本" covers four. A match never starts on a second cell, so "本" is not found in the middle of 日本's cells.
  - `matches_on` highlights by the match's cells; the window it looks back across a wrap is two cells a character.
  - `match_cells` gives term the cells of the match it found. term passes that, not the query's length, to `match_end`, so a found "日本" is selected whole (`user/src/bin/term.rs`).

## Bugs

None found in this change. Two things in term-25 and term-find-wrap-1 that this fixes, each named in its own journal as missing, not as a bug:
- **Stops fixed at 8:** evidence, `printf '\033[3g\033[5G\033H\r\tX'` put the X at column 8, not column 4. Cause: term-25's `tab_forward` computed every 8. Fix: the stops above. Proof: `tab_stops_are_set_cleared_and_reset`; a mutation that makes `tab_forward` ignore the stops (every 8 again) fails it and the soft reset's test.
- **Wide characters never found:** evidence, searching for "日本" after `printf 'x日本y'` found nothing. Cause: `line_at` reads a second cell as a space. Fix: `match_at`. Proof: `a_search_steps_over_a_wide_characters_second_cell`; a mutation reading the second cell as a space again fails it.

## Tests

- **console:** 59 pass, 1 ignored (56 before, the merged base); 3 new.
  - `tab_stops_are_set_cleared_and_reset`: HTS; TBC 0 and 3; another number clearing nothing; CBT to a stop set and to the first column; no stop left - the last column; a full reset; a wider screen; HTS about to wrap.
  - `the_soft_reset_sets_modes_back_and_keeps_the_rest`: insert, the hidden cursor, the region and the pen set back; the screen and the stops kept; the cursor's shape changing nothing.
  - `a_search_steps_over_a_wide_characters_second_cell`: found, its cells (4), its end, narrow and wide mixed, no match starting on a second cell, highlighted whole, and across a wrap where the wide character started the next row.
- **Mutations:** three, each failing a test - the stops ignored, the second cell read as a space, the soft reset doing nothing.
- **gui:** 251 + 8 + 1 pass.
- **term:** clippy release builds; no warning in the changed lines.
- **The kernel:** `cargo check` of kernel64 passes; its console uses this crate.

## What is still missing

- Stops are not kept per screen: the alternate screen shares the main one's, as in xterm.
- The search's case folding is still ASCII's only (Unicode case folding), and there is no "3 of 12" count yet.
- Combining marks: a search for a letter with a mark compares the base character only, as before.
- `CSI ? 5 W` (DECST8C, stops back to every 8) and the tab stop report (`CSI 2 $ w`) are not done.

## The goals

The terminal does what its terminfo entry promises and what programs written for xterm send, so programs ported to TheTaaJ look as they do elsewhere. The search finds what the user sees on the screen, in any script the screen shows.

## Testing note

Not booted yet. The boots: gui64-test and aarch64-gui-test (their screen-text and search checks must still pass; their search is ASCII on one row), and boot64-test (the shell's text console uses the same grid). By hand in the terminal:
- `printf '\033[3g\033[5G\033H\r\tX\n'` shows X in column 5 (four spaces, then X);
- `printf '\033[3g\tX\n'` shows X in the last column;
- `printf 'abcdef\r\033[4h\033[!pZ\n'` shows `Zbcdef`: after the soft reset insert mode is off, so Z is written over the a, not pushed in;
- `printf 'x日本y\n'`, then Ctrl+Shift+F and `日本`: found, selected across both characters, highlighted as four cells.
