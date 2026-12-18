# Tabs that move, back tabs, REP and insert mode (term-25)

*Journal entry #NNN · MaK-WSL/desktop, 2026-12-18. On `main` (85e38ce33). K269, the terminal's control codes: four of the sequences xterm-256color's terminfo promises that `console::Grid` did not do, and the tab that wiped text.*

## Why

The shell sets `TERM=xterm-256color` (K269, `user/src/bin/shell.rs`). A program that reads that terminfo entry may send anything it lists. Four of those sequences were swallowed by `console::Grid`:

- `rep` (`CSI n b`): curses sends it for a run of one character, such as a box's line or a row of blanks. The run was simply missing.
- `cbt` (`CSI Z`): the cursor stayed where it was.
- `smir`/`rmir` (`CSI 4 h`, `CSI 4 l`): characters were written over the row instead of into it.
- CHT (`CSI n I`) is not in the entry, but it is xterm's, and it goes with CBT.

The worst gap was the tab. `it#8` tells curses that tabs stop every 8 columns, so it moves right over drawn text with `\t`. The grid wrote spaces up to the stop, which wiped that text.

## What changed

All in `console/src/lib.rs`:

- **`\t`** moves the cursor to the next stop, as the VT100's and xterm's tab does, and writes nothing. It never goes past the last column. A cursor about to wrap stays as it is (`tab_forward`).
- **`CSI n I`** (CHT) moves n stops forward; **`CSI n Z`** (CBT) moves n stops back, to column 0 at the least. The stops are fixed every 8 (`TAB`).
- **`CSI n b`** (REP) puts the character just put n more times, through `put`, so it wraps, takes two cells when wide, and is drawn as written characters are. The count is capped at the screen's size, as every count is (`n`). Nothing is repeated after a control code, another escape, or a sequence that ends without acting. This follows ECMA-48: "the preceding graphic character".
  - To make that possible, `last` (where the last character went, which marks also use) is now kept through `ESC [` until the sequence's end. Before, any ESC cleared it.
  - Every other way out of an escape still clears it, as before. A mark after an escape sequence therefore still gets a cell of its own.
- **`CSI 4 h` / `CSI 4 l`** (IRM) turn insert mode on and off, as a new mode bit, `INSERT`.
  - With the bit set, `put` first moves the rest of the row right by the character's cells (`insert_blanks`, the code ICH uses). Each moved cell is sent as damage, rather than `Scrolled`, so a typed character in insert mode redraws its row's end, not the screen.
  - `ESC c` clears the bit, with the other modes.
  - A kept grid (`adopt`) keeps it, because the bit is part of `MODES`. A terminal built before this drops the bit through the same mask. `LAYOUT` is unchanged: no field was added.
  - Other ANSI modes (2, 12, 20) are still ignored. A private `?4` is not insert mode.
- `docs/terminal.md`: the tab's row, and rows for CHT, CBT, REP and IRM.

## Bugs

- **The tab wiped what it moved over.**
  - Evidence: `abcdefghijklmnop`, then `\r\tX`, left `        X` followed by the rest; the first eight characters were gone. The old code was `while self.column < stop { self.put(' ', damage) }`.
  - Cause: the tab was written as spaces up to the stop, not as a move.
  - Fix: the tab only moves the cursor (`tab_forward`).
  - Proof: `tabs_move_over_text_and_back_without_wiping_it` passes; with the old loop put back, its first assert fails.
- **A tab near the right edge used to write up to the edge and leave the cursor about to wrap.** The next character then started a new line, where xterm writes it in the last column. The tab now stops at the last column; the same test checks this.

## Tests

`cargo test -q` in `console/`: 55 passed, 1 ignored (it was 52). The new tests:

- `tabs_move_over_text_and_back_without_wiping_it`: the tab over text, the last column, a cursor about to wrap, CHT, and CBT at 0, inside the first stop and with a huge count.
- `rep_repeats_only_the_character_just_put`: a run, REP twice in a row, a wide character wrapping, nothing after `\r` or after SGR, nothing at the start, and a count of 2³²-1 capped at the screen's most.
- `insert_mode_moves_the_row_right`: text moved and pushed off the edge, damage for the moved cells, a wide character, off again, `?4` not insert, 4 found among other parameters, kept by `adopt`, and ended by `ESC c`.

Also run:

- The existing `tabs_and_unicode_and_control_codes` still passes.
- `cargo test -q` in `gui/`: 251 passed, plus 8 and 1.
- `cargo clippy --release --bin term --bin shell --bin display` in `user/`: built. The one warning is in `shell/login.rs`, which predates this change.

## What is still missing

- Setting tab stops: HTS (`ESC H`) and TBC (`CSI g`). These need a stop per column in the grid, kept in its layout. `tabs` and `tput init` send them; until then they are swallowed and the stops stay every 8.
- DECSTR (`CSI ! p`), the soft reset, and DECSCUSR (`CSI n SP q`), the cursor's shape. Both are still swallowed.
- Nothing here was seen on a booted system. See the testing note.

## The goals

- The microkernel's goals: no change. This is all in the terminal's own model, in user space.
- No growth in the grid's memory, and no layout change. The new state is one mode bit.
- Every count is still capped at the screen's size, so no byte stream can make the terminal loop longer than it already could.

## Testing note

Host tests only: no boot was run. Boots that need to pass before merging:

- `gui64-test` and `aarch64-gui-test`: the terminal's grid is in every desktop. Their checks on the screen's text must still pass with the tab no longer writing spaces.
- `boot64-test`: the text console's shell output (`console::Grid` in `display` and `shell`).
- By hand, in the terminal: `printf 'abcdefghij\r\tX\n'` should show `abcdefghXj`. `printf 'a-\033[5b|\n'` should show `a------|`. `printf 'abcdef\r\033[4hXY\033[4l\n'` should show `XYabcdef`.
