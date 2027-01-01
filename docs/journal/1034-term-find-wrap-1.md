# term-find-wrap-1: the terminal's search runs across a wrapped line (K274)

*MaK-WSL/desktop, 2026-12-18. K274's rest. On `main` (63ee58680). It changes `console/src/lib.rs` (the search, not the parsing) and `user/src/bin/term.rs`.*

## Why

Most of K274 is in main already: Ctrl+Shift+F finds text in the output and the history, older and newer, whatever the case (term-2, entry 523); every match in sight is highlighted (term-10, entry 535); Ctrl+click opens a path or an address (term-2). One gap was written into `Grid::find` itself: "a match lies within one line (a line longer than the screen is wide is several)". The text most worth searching for is often the longest: a path, an address, a compiler's message, wrapped by the width. A part on each row was never found, nor was anything longer than the screen is wide - even though the grid has kept which rows go on since term-19 (the screen's `wrapped`, the history's `CONTINUES` flag), and keeps a wrapped row's blanks, as they are text in the middle of its line.

## What changed

- **`console::Grid`** (the search only; the parser is untouched):
  - `goes_on(line)`: whether a line of `lines()` goes on into the next, and how many of its cells are its text then - from the history's flag (a new `History::continues`) or the screen's `wrapped` mark. The last line goes nowhere; on the alternate screen there are no marks and no history, so nothing changes there.
  - `walk(line, column)`: the place that many cells in, read on across a wrap; None past the width of a line that ends.
  - `matches_at`: a match at a place, through `walk`. `find` and `matches_on` use it, so both see the same matches.
  - **`find`** looks for starts on each line's text (or its whole width, if it ends), and a match may run on into the next lines - but never across a line's real end. A query longer than the screen is wide can now be found, if the text it matches is one long line.
  - **`matches_on(needle, line, found)`** gives each match's cells on that line, `start..end`, and whether it began on a line above - the rest of a match across a wrap - so it is drawn on each of its rows but counted once.
  - **`match_end(line, column, length)`**: the last cell of a match, on a later line if it runs across a wrap.
- **`term`**:
  - the found match is selected whole: its end comes from `match_end`, on a later row if the match runs across one (the view shows that row - the match's line is centred, or the text's end is at the bottom);
  - `Matches` keeps whether each piece is the rest of a match; the log's "N in sight" counts matches, not pieces (`Matches::count`), so a match across a wrap is one.
- **A behaviour kept exact:** going on from `(line, usize::MAX)` (term's first search forward) used to wrap the column round to 0 in a release build, which started at the line's first column - and would panic in a debug one. It is now `wrapping_add` on purpose, and said in `find`'s comment.

## Bugs

None found in the change. My second reading checked:
- `walk` ends: `goes_on` is None for the last line, and each step goes one line on;
- `matches_on`'s look upwards stops once the lines between hold the whole query, and checks only the starts whose match could reach this line;
- a match on a line that ends still stops at the width, as before: the old test's "more than a line is never found" holds for lines that end;
- the kernel's console uses the crate, but not the search; it still takes no memory.

## Tests

- **`console`: 53 passed, 1 ignored** (52 before). New: `a_search_runs_across_a_wrapped_line` - a 22-character line wrapped into three rows of ten, its first row in the history:
  - "/usr/lib" found from the history into the screen, both ways, its last cell on the next line;
  - "thing" found between two of the screen's rows;
  - the whole line, longer than the width, found;
  - each line's pieces, with the "begun above" flag;
  - nothing found across a real end ("onea", "ngend");
  - going on from `usize::MAX` starts at the line's first column.
- **Mutation:** with `goes_on` always None (the wrap marks ignored) the new test fails at its first find.
- The old `every_match_on_a_line_term_10` and `a_search_finds_text_in_the_history_and_on_the_screen` pass unchanged, apart from the callback's new arguments.
- `gui`: 251 + 8 + 1 passed. `term` builds with clippy (release), no errors and no warnings in the changed lines.
- `journal-check` and `lanes-check` pass.

## What is still missing

- A match across a wide character's cells: the search reads a wide character's second cell as a space, as before, so "日本" written in four cells is not found.
- Matching beyond ASCII's case (Unicode case folding).
- The count of matches in the whole text ("3 of 12"): only those in sight are counted.
- Links underlined when the pointer is over them (term-2's "Not done": the window is not told where the pointer is unless a button is down).

## The goals

- **Usable:** what is searched for is what the user saw - a long path is one string on the screen, whatever the width did to it.
- **Robust:** every index into the history still goes through `History`'s bounded reads, and a match never reads past the last line.
- **Small:** no memory, no new state: the marks term-19 already kept.

## Testing note

Not booted yet. gui64-test and aarch64-gui-test should pass unchanged: their search ("printf") is on one row, and its "N in sight" is still at least 1. By hand in a terminal of 80 columns: `echo` and a word of about 70 letters, then `/usr/local/lib/thing` (enough that the line wraps inside "/usr/local"), then Ctrl+Shift+F and type `local/lib`: the match is found and selected across the two rows, and highlighted on both; `/usr/local` too. Typing text that would need the next line's start after a line that really ends (the prompt's first word) finds nothing.
