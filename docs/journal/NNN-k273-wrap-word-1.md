# k273-wrap-word-1 (M8, K273): a double click takes a wrapped path or address whole

*Journal entry · TheJat-WSL, 2026-12-23. On k274-fold-1 (944726d96). TheTaaJ: gui (`gui::terminal::word_across`, `WORD_ROWS`, a test), console (`Grid::goes_on` made public, unchanged), term (the double click). No kernel change. K273's one leftover, named in its row: "a double-click's word across a wrapped line".*

## Why

A double click in the terminal selects and copies the word under the pointer. `gui::terminal::word_at` counts a path's characters as part of the word (`-_.~/:@%+#=`) so that a path is taken whole (term-3, entry 524). But it was given only the row clicked. A long path, a URL or a compiler's `file:line:column`, wrapped by the window's width, was copied as the piece on that row. Pasting it gave a path that does not exist. The longest words are the ones most often wrapped, and the ones most worth copying.

## What changed

- **gui::terminal::word_across(line, column, lines, text)** finds the word under a cell when a line may go on in the next.
  - It walks back to the logical line's first row and joins each row's text: what `console::Grid::goes_on` says for a wrapped row, the whole row for the last. `word_at` then runs on the joined line.
  - It returns the word's first and last cells, each as a (line, column).
  - A line that ends, even exactly at the edge, ends its word. A click past a wrapped row's text (the padding a wide character left) finds nothing.
  - At most WORD_ROWS (32) rows are read either side of the click, which bounds a click's work. A history line can run for thousands of rows.
- **console::Grid::goes_on** is public. It is unchanged: term-19's mark, read on the screen and in the history.
- **term:**
  - A double click asks `word_across` with the lines and marks of the grid seen from the oldest line (`line_at`, `goes_on`).
  - The selection runs from the word's first cell to its last, across rows, and is copied as before (`copy_selection`).
  - A word that runs above or below the view is selected as far as the view shows: the selection is the view's (K120).

## Bugs

1. **A test that could not see a line's end.** Found by mutation: the mutant that never stops at a line that ends (1) passed the first test, which joined the next line anyway. Every row in it ended in blanks, so the next line's word stayed apart. Fix: a case where a line ends exactly at the edge, `abcdefgh`, with `ijk` on the next line: each is its own word. Proof: mutant 1 fails.

No bug was found in the code.

## Tests

- `cd gui && cargo test --release`: 294 pass. New: `a_double_click_takes_a_word_across_a_wrapped_line`. It covers:
  - a path over three rows of 8, clicked on each row, taken whole;
  - words on one row;
  - a line that ends, with blanks and exactly at the edge, not joined;
  - a blank, and no such line;
  - a wrapped row's padding not clickable;
  - an endless line read WORD_ROWS either side.
  The old `a_double_click_takes_a_word_or_a_path` passes unchanged.
- `cd console && cargo test --release`: 72 pass.
- Mutants, by hand: 6 tried, 6 caught (one after Bugs 1):
  - no walk back;
  - no stop at a line's end (1);
  - a click past a row's text taken;
  - a wrapped row's padding taken as text;
  - no bound back;
  - no bound forward.
- user/: `cargo clippy --release --bin term` shows the same 16 warnings in term.rs as main, none new. `cargo check --release --target aarch64-unknown-none --bin term` passes. gui's `cargo clippy --all-targets` shows nothing in terminal.rs.
- **Not booted.**

## What is still missing

- A word whose rows run past the view is selected and copied only as far as the view shows it, because a selection is the view's.
- A wide character's tail reads as a blank to `line_at`, so a word in CJK is cut there, the same as on one row before.

## The goals

No change: the terminal's own handling of its pointer, in user space; a click's work is bounded (WORD_ROWS).

## Testing note

Not booted. Boot steps for MaK-WSL:

1. `make run64` (or `make gui64`), open the terminal, and make its window narrow (or split it with Ctrl+Shift+D) so that 40 columns or fewer show.
2. `echo /very/long/path/that/the/width/wraps/over/several/rows/file.txt here`

| Do | You should see |
|---|---|
| Double click on the path's second or third row | the whole path selected, over every row it takes; the log `[term] copied 63 bytes (double click)` (the whole path; before, only its piece on that row) |
| Paste it with Ctrl+Shift+V at the prompt | the whole path, once |
| Double click `here` | only `here` |

Automated: `make gui64-test` (the double click's existing check is on a word on one row; unchanged).
