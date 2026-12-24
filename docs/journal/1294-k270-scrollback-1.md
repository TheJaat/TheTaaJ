# k270-scrollback-1 (M8, K270): thousands of lines of scrollback in the same memory, and the terminal's parser fuzzed

*Journal entry · TheJat-WSL, 2026-12-23. On main (80f402666). TheTaaJ: console (lib.rs, reflow.rs and their tests), fuzz (a new `terminal` target), tools/fuzz.sh (its seeds). No kernel change. M8's "a terminal that does everything K269-K274 say": K270 asks for thousands of lines; the terminal kept 1000.*

## Why

The terminal's history (term-1, entry 521) kept 1000 rows in 192 Ki words (768 KiB): two words a cell, a character and a look. A long build's output or a test's log is more than that, and K270 asks for "thousands of lines kept ... within the terminal's memory budget". The budget is fixed: the first pane's grid lives in init's kept memory (K115), 2 MiB, and the grid already took 1,543,680 bytes of it, with the other panes' slots and a 64 KiB margin after it (term-24). Words could not simply be added.

Most cells of a row share their look with the cell before them: a plain line has one look, `ls` in colour a few. So a row now keeps its look once a change, not once a cell, and the same words hold about twice the rows.

The console crate had no fuzz target, although every program's output is its input. One is added here.

## What changed

- **A history row's form (`console::put_row`):** a header (its cells, its count of look changes, whether it goes on in the next), its first look, one word a character, then a (column, look) pair for each cell whose look is not the one before it. That is 2 + n + 2 x changes words, where it was 1 + 2n. A plain row of 36 characters takes 38 words instead of 73.
- **A cell's look** is found by halving the row's changes (`History::cell_at`), so reading a row stays cheap even when its look changes at every cell.
- **HISTORY_LINES is 5000** (it was 1000). HISTORY_WORDS is unchanged: 192 Ki words hold 5000 rows of 36 plain characters, about 2000 of 96. A row whose look changes at every cell costs more than before (2 + 3n), so fewer of those are kept. The oldest go first, as before. The grid grows by the 16,000 bytes of the larger `starts` ring (1,559,680 bytes). term.rs's compile-time check that init's kept memory still leaves KEPT_MARGIN passes.
- **A row that goes on from another** (a long line wrapped) keeps a change at its first cell when its first look differs from the last look of the row before. This keeps a line's word count independent of where it is cut. Without it, re-wrapping would make a line's words grow while its rows shrink, or the reverse (see Bugs 1).
- **Re-wrapping in place (`History::rewrap`, term-19)** now counts each line's words exactly (`reflow::layout`, counted the way `put_row` writes them) and compares them with what the rows' headers say (`words_of`). Before, it computed the size as n + 2c. A line counts as growing if its rows or its words grow, and as shrinking if either shrinks. A history in which they disagree (memory found after a crash) is refused, as a line that both grows and shrinks always was, rather than written over.
- **The colours in use (term-7's `collect_colours`)** read the history's looks once a change (`History::looks`), not once a cell.
- **LAYOUT is 11** (0x5447_000B). The first start of a terminal after an update finds its old grid in a layout it does not know, says so, and starts with a blank screen, once (term-7's rule). The other panes' kept slots are cleared at the same time, as term.rs already does for a foreign grid.
- **fuzz/src/bin/terminal.rs:** any bytes written to a grid, with resizes, searches and counts, the text kept for a crash, and words of the grid's memory overwritten and then adopted, in any order. tools/fuzz.sh gives it three seeds: colours of every kind, screen control (regions, the alternate screen, reports, the cursor's shape), and text (combining marks, wide characters, Devanagari, OSC 0, 7 and 8, tab stops), with resizes and a memory change between.
- Seven clippy warnings in console (four in its tests, three pre-existing in lib.rs) are fixed, so the crate is clean.

## Bugs

1. **A full history would have been thrown away at the next change of width.** Found in review of the first version of the new form, then proved by a test written for it. Evidence: in that version a row kept only the changes inside it, never one at its first cell. A line's words then depended on where its rows were cut: a change that fell on a cut was free, and one inside a row cost two words. Narrowing a line could make it shorter in words while it gained rows. Rewrap's in-place passes need every line to move one way (the narrower pass writes backwards and needs every line no shorter), so such a history would be refused and emptied. Cause: the size was not a function of the line alone. Fix: a row that goes on from another keeps a change at its first cell whenever its look differs from the row before. A line's changes are then the same however it is cut, its words are exactly two per row plus the same constant, and they grow and shrink with its rows. The oldest row of a full history is often the middle of a line whose start was dropped. That row keeps its first-cell change, and rewrap counts and writes it (`row_leads`). Proof: `a_line_whose_start_was_dropped_is_wrapped_again_whole` fills the history with lines of 20 rows, each row a different colour, so that the oldest row starts mid-line. It then narrows the history to 5 columns and widens it back, and checks that the history is kept and the newest 200 lines' text and looks are as they were. The mutants that drop the first-cell change in `put_row` (0), in `row_leads` (1) or in `layout` (3) each fail it.
2. **Rows that went on would have run into the oldest row once the ring was full.** Found by mutation: the mutant that leaves the first-cell change out of `push`'s room count (11) passed every test. Evidence: `push` asks for room for `need` words, and `put_row` then writes `need + 2` when the row keeps a first-cell change. With the ring full, the newest row's end would run two words into the oldest row's header. Cause: no test filled the ring by words with rows that go on. Fix: no code change; the count was right. A test now covers it: `a_ring_full_of_rows_that_go_on_never_runs_into_its_oldest` writes 3000 lines of random length up to three screens wide, half of them a look a cell, filling the ring many times. After each line it checks that the oldest row's cells are the letters written and that the ring's used words are exactly the sum of its rows' sizes. Proof: mutant 11 now fails it.
3. **A row's first look, if left out of the colour collection, would have shown as the default colour.** Found by mutation: skipping the first look in `map_attrs` (4) survived `more_colours_than_slots_of_term_7`. That test writes one unbroken gradient, so every row goes on from another and its first cell's look is a change, never the first-look word. Fix: no code change; the code was right. A new test covers it: `a_gradient_in_lines_gives_its_colours_up_close` writes the gradient in lines of 79 cells, each ended, and checks every cell of the history against the colour written, which must be exact or the nearest of the 256. term-7's test also checks every history cell now, not two. Proof: mutants 4 and 5 (`looks` skipping the changes) fail.

Found and not fixed, the same before this branch (checked by running the new test on main's code). A blank cell with a look of its own at a line's end can be handled differently by the screen's re-wrap and by the history's trim, so one blank row more or less after a narrowing. It also loses the look of the blank a wide character leaves at a row's edge. See "What is still missing".

## Tests

- `cd console && cargo test --release`: 71 pass, 1 ignored (the timing below). New:
  - `the_history_keeps_every_look_as_the_screen_had_it`: an oracle. The same text, generated from 12 seeds (colours of each kind, styles, wide characters, a look a cell, lines longer than the width), is written to a screen of 120 rows that holds it all and to one of 3 rows whose history holds the rest. Every line is compared cell by cell, character and look. The comparison is repeated after re-wrapping at 23, 61, 9 and 37 columns: the history in place, the tall screen by its own reflow.
  - `thousands_of_lines_are_kept`: 5100 lines of a build's output with a coloured word each, all 5000 kept, the oldest whole and its looks right; the worst case of a look a cell bounded and whole.
  - `a_line_whose_start_was_dropped_is_wrapped_again_whole` (Bugs 1).
  - `a_ring_full_of_rows_that_go_on_never_runs_into_its_oldest` (Bugs 2).
  - `a_gradient_in_lines_gives_its_colours_up_close` (Bugs 3).
  - `a_history_row_read_from_any_words_stays_inside`: 200 rounds of random words over a history's first 64, then every cell read, the looks walked, and the history re-wrapped twice, all with no panic.
  - `a_history_whose_words_disagree_with_its_rows_is_refused_not_written_over`: a row's change count lowered, as a crash might leave it. Re-wrapping must then empty the history rather than write over the next line. The same history written by this code is re-wrapped whole.
- Mutants, by hand (`python3` replacing one expression, the tests run, the file put back): 13 tried, 10 caught. The 3 not caught are equivalent:
  - `push` keeping the lead after dropping every row: unreachable, since a row needs at most 962 of 196,608 words;
  - `write_line` not writing the first-cell change: writing fewer words than `layout` counted leaves two unused words, and the next re-wrap counts what is written;
  - `row_shape` not bounding a header's change count: it only bounds the work on memory found after a crash, and every index is taken `%` the ring.

  `rewrap` growing by rows only (8) survived at first and is caught by the disagreement test written for it.
- `FUZZ_JOBS=1 nice tools/fuzz.sh run 300 terminal`: 300 s, coverage 1672, 1143 inputs kept, no crash. Invariants: the size and cursor within bounds, the history within HISTORY_LINES, `lines()` = history + rows, every line readable, replies within REPLIES_MAX.
- `cargo test --release -- --ignored --nocapture reflow_cost`: a full history of the widest lines re-wrapped from 319 to 200, 80 and back to 320 columns takes 0.8, 1.6, 1.6 and 1.5 ms. That is the same order as before; this history holds 600 such rows.
- `cd lineedit && cargo test --release`: all pass. `cd gui && cargo test --release`: all pass.
- `RUSTC_BOOTSTRAP=1 cargo clippy --release --all-targets` in console: no warnings. In user/, `cargo clippy --release --bin term` and `cargo check --release --target aarch64-unknown-none --bin term` build. term.rs's own clippy warnings (the static `&raw` pattern, `drop` of a surface) are as on main; this branch does not change term.rs.
- **Not booted.**

## What is still missing

- The terminal's memory budget itself: HISTORY_WORDS is unchanged at 768 KiB. A bigger history means a bigger KEPT_SIZE (TheKernel's abi) or smaller slots for the other panes.
- A blank cell with a look of its own at a line's end: the screen's re-wrap and the history's trim can count it differently. The blank a wide character leaves at a row's edge keeps no look in the history. Both are the same as before this branch.
- The other panes' histories through a crash are still what fits in their 64 KiB slots, as text (term-28).

## The goals

The microkernel's goals: no change. This is the terminal's own model, in user space, inside the same fixed memory, and a crash still finds nothing it reads outside itself (`%` on every index, the change count bounded by the cells). Usable by default: a build's whole output is kept without the user setting anything.

## Testing note

Not booted. Boot steps for MaK-WSL:

1. `make run64` (or `make gui64`), then open the terminal.
2. Fill the history with plain text and with colour:
   - `sh -c 'i=0; while [ $i -lt 3000 ]; do echo "line $i of the history"; i=$((i+1)); done'` (sh's loops and arithmetic, entry 82)
   - then `ls /bin` a few times, which is in colour.

| Do | You should see |
|---|---|
| Shift+PageUp until it stops, or the wheel | the top is `line 0 of the history`: all 3000 lines kept (before, about the last 1000) |
| Scroll through the coloured `ls` output | names in the colours they had on the screen |
| Make the window narrower, then wider again (drag its edge, or Ctrl+Shift+D to split) | the lines wrap again, the text and colours whole, and the top line still there |
| Ctrl+Shift+F `line 0 of` | found, at the top |
| The first start after this update, if a terminal was running before it | `[term] the kept text is in a layout this terminal does not know (0x5447000a, not 0x5447000b): starting with a blank screen`, once |

Automated: `make boot64-test` (the terminal's crash, `pane 1 put back`, now reads the new history form) and `make gui64-test`.
