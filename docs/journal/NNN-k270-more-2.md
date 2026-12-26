# k270-more-2 (M8, K270): no lines lost to a narrow window, marks kept, a faster search, the budget taken at once

*Journal entry · MaK-WSL, 2026-12-25. On main 831046758 (k270-more-1 merged), branch k270-more-2. TheTaaJ: console (`lib.rs`, `reflow.rs`, `deep.rs` and their tests), user (`term.rs`: the setting watched), docs/terminal.md, K270's row. No kernel change. k270-more-1's journal listed what was still missing. This entry builds four of those items. The other panes' histories through a crash are still left.*

## Why

k270-more-1 gave each pane a second history in the terminal's own memory (`console::Deep`, 8 MiB by default). Its journal listed what it did not do yet:

1. **A narrower window lost lines.** The rows list (8 bytes a row) counted against the budget. At 33 columns a plain line of 79 takes three rows, so the oldest lines were dropped to make room, and they did not come back when the window widened: 86,872 lines became 72,716 after 33 columns and back. The kept history (init's 960 KiB) was not refilled either. After a narrow moment it stayed a third empty, and a crash kept that much less.
2. **A cell's marks were dropped** as its row scrolled off: "é" written as e and U+0301 came back as "e", and a Devanagari vowel sign was lost. This was true in both histories, since before K270's steps.
3. **A search that finds nothing in a full 8 MiB history took up to 0.2 s** on the host (0.4-0.6 s under load), more on a slow machine. Term counts matches as a search is typed, so the time was paid at every key.
4. **`terminal.scrollback` was read only when the terminal started.**

## The design

### 1. A narrower window loses nothing, and a wider one fills the kept history again

- **The rows do not count against the budget** (`Deep::used` = the rows' bytes and 16 bytes a line, the same at any width). The rows list still costs memory, so it is capped separately (`Deep::row_cap`): a quarter of the budget, at 8 bytes a row. For 8 MiB that is 262,144 rows, enough for every plain line of 80 the budget holds at any width down to 27 columns. Past the cap the oldest rows are hidden, not dropped (`hide_for`: `row0` moves past them). They are compacted away a quarter of the cap at a time, so taking a row never moves the whole list. `hides()` says whether any are hidden, and `recut()` reads them again when the width or the budget lets more fit. A single line with more rows than the cap keeps its newest rows readable (`cut` skips its first ones).
- **What the kept history gives up as it is wrapped again is lent** (`take(..., lent: true)`, `Deep::lent`, at most `LENT_MAX` = all the kept ring holds as `take` counts it). Those bytes are held past the budget, so nothing older is dropped to make room for lines that were only moved. `limit()` = budget + lent. New text scrolling off (`lent: false`) still keeps to the budget alone. `lent` grows by exactly what `used` grows by: a line's cost only when the row starts a new line. A refused `take` puts it back.
- **A wider window fills the kept history again** (`Grid::refill`, after the screen is wrapped again). The newest closed lines of the terminal's history are written back in front of the kept ring's oldest row, as `write_line` would write them at the new width (`cut_line`: rows cut as `rows_of` cuts, a wide character's head moved to the next row with its tail, the look leading each row). They are written while their bytes, and a spare byte, fit (`push`'s rule: an end that caught up with the oldest row's start would make a full ring look empty), and while the rows fit `HISTORY_LINES`. Each line taken back is popped from the terminal's history (`pop_newest`), and what it lent is given back. A line that goes on into the kept history stays where it is.
- **A re-wrap now catches rows cut elsewhere** (Bug 1). A line whose rows are as many and as long in bytes, but cut at other columns (47 cells: 33 + 14 at 33 columns, 40 + 7 at 40), is now written again. Before, a history in which no line grew or shrank was left as it was.

### 2. A cell's marks kept in both histories

- **The row form** gets cell bytes 0x82-0x84 (`MARKED_CELL`..`MARKED_LAST`): a cell with one, two or three marks. Its base comes first in the row's UTF-16 list, then its marks, two bytes each (only BMP marks; a mark outside it, which no font has, is dropped as before). The row's PAIRS flag is set, so readers walk the list. A row without marks is written byte for byte as before. LAYOUT is 16: a kept text from an older terminal is a blank screen once.
- **The cost is bounded:** `UNITS_EACH` = 2 + 3 units a cell at most, checked at compile time against the row's 11-bit unit count. A row of 320 marked cells fits.
- **Readers:** `cell_in` returns a marked cell's base with MARKED set, `marks_in`/`read_marks` its marks (never past the row's list; a surrogate or 0 read from memory after a crash is dropped), `row_in` steps over them. `Grid::shown` puts them on screen as for a screen cell. A search compares a cell's base, as on the screen.
- **Through every move:** a row leaving the screen (`keep_line`, through `entry_marks`), a re-wrap of the kept history in place (`copy_line` copies marks to the scratch's end: three words per marked cell, `scratch_mark`; a line whose marks do not fit is not wrapped in place, and the kept history goes whole to the terminal's own, Bug 2's test), the screen wrapped again (`reflow_screen` then `marks_to_entries`), rows spilling to the terminal's history and back (`refill`).

### 3. A search that finds nothing, faster, with no second copy

`Grid::find` and `count` call `match_at` at every column of every line. `match_at` reads each cell through `line_cell`, which looks up the row (a ring, or `Deep`'s chunks) every time. Before this branch, a search for "xxq" read about three cells per column.

- **`Quick`** (on the stack: the kernel's console has no heap): for each history line, its characters are read once into an array of at most `MAX_COLUMNS` (`quick_line`: `History::row_chars`, `Deep::row_chars`). The needle's first 8 characters are folded once. `may_start(column)` says no only where `match_at` would say no: it compares the needle's characters in order, as far as they lie inside the row, folding as `match_at` does. A wide character's second cell is stepped over, and a control character reads as a blank. A match that runs past the row (across a wrap) is left to `match_at`. A column past the row's text may start a match only if the needle starts with a blank.
- **No copy of the history is kept** (the item's condition): the array is one line, read again for the next.
- **`Deep::chunk_of`** remembers the chunk it read last (`hint`). A line's cells are read left to right, so each read continues from the previous one instead of walking from the line's start. This was also Bug 3.

### 4. `terminal.scrollback` taken at once

- Term watches the setting (`abi::settings::WATCH` with its name, as the voice's settings are watched). It asks only a settings service that answered the first read, and waits `SETTING_WAIT` at most. If there is no watch, a change waits for the next start, as before, and this is logged.
- The watch channel is the last handle in the main loop's wait list, so the panes keep their places in it. On a change (the exact name: the watch is a prefix), every pane's `Grid::set_scrollback` takes the new budget (`Deep::set_budget`: the oldest lines go until what is kept fits, then the rows are cut again, since the rows cap follows the budget). Each later pane gets it too (`SCROLLBACK`). A pane whose history changed length is shown from the bottom, with its selection dropped and its search recounted. A budget of 0 empties the terminal's history, including what was lent. The log says `[term] scrollback: N MiB a pane, now`.
- If the settings service ends, its channel closes and the watch is dropped, so a closed channel never wakes the terminal again and again.

## Measured

Host, release builds. The machine was loaded (load 8-12: other trees' tests), so the "before" and "after" runs are interleaved: before (main's console, a copy with the same benches), after, before, after. Times are noisy; compare within a pair.

`history_capacity` (each kind of text written until the history stops growing):

| Text | the kept history (960 KiB) | with the terminal's own (8 MiB), k270-more-1 | k270-more-2 |
|---|---|---|---|
| a build's lines, 36 cells, a coloured word | 20,000 (its line cap) | 134,912 | 149,055 |
| plain lines of 80 | 11,299 | 86,872 | 92,741 |
| plain lines of 320 | 3006 | 26,905 | 27,462 |
| Cyrillic, 60 letters | 5228 | 44,796 | 46,348 |
| Devanagari, 60 letters | 5228 | 44,796 | 46,348 |
| CJK, 39 wide characters | 5994 | 50,614 | 52,597 |
| a look a cell, 80 | 1771 | 16,259 | 16,462 |
| `size_of::<Grid>()` | 1,816,320 bytes (unchanged) | | |

More rows fit because the rows list no longer counts against the budget.

`deep_cost` (`reflow::deep_cost`, ignored; `cargo test --release -- --ignored --nocapture deep_cost`): a pane filled until its history stops growing, then resized in turn. Run 1 / run 2:

| Text | 200x60 | 80x24 | 33x24 | 320x120 | 80x24 again | lines in all, before → after the resizes |
|---|---|---|---|---|---|---|
| Latin 79, before | 5.5 / 5.4 ms | 4.5 / 4.5 | 13.2 / 14.8 | 8.7 / 8.6 | 3.0 / 2.9 | 86,872 → 72,716 |
| Latin 79, after | 6.7 / 6.8 | 5.9 / 5.7 | 16.9 / 15.2 | 14.8 / 14.6 | 5.8 / 5.8 | 92,741 → 92,756 |
| Cyrillic 79, before | 3.1 / 3.1 | 2.5 / 2.4 | 11.7 / 8.2 | 7.0 / 7.1 | 2.4 / 2.3 | 35,196 → 33,198 |
| Cyrillic 79, after | 4.0 / 3.8 | 3.0 / 2.7 | 10.3 / 9.2 | 7.7 / 7.8 | 2.9 / 2.7 | 36,152 → 36,167 |
| CJK 39, before | 24.3 / 25.3 | 23.4 / 29.8 | 35.1 / 48.5 | 26.7 / 34.3 | 21.6 / 38.6 | 50,614 → 46,579 |
| CJK 39, after | 25.9 / 25.5 | 24.9 / 24.9 | 38.0 / 36.9 | 33.5 / 31.6 | 25.1 / 25.3 | 52,597 → 52,612 |

- **No lines lost:** after 33 columns and back, all the lines are there (15 more: the screen's lines, pushed up by the resizes). Before, 14,156 Latin lines were gone.
- The kept history after the resizes: 11,299 rows (Latin), as full as before the resizes. Before this branch it was 6666.
- A resize costs about 1-6 ms more. The refill copies up to 960 KiB back into the kept ring (320x120 then 80x24), and it is paid once per batch of resize events, as before.

The same bench, a search that finds nothing (`Grid::count`, as term counts while a search is typed), and reading every line (`line_at`):

| Text | needle | before | after |
|---|---|---|---|
| Latin 79 | qz | 136 / 136 ms | 47 / 45 |
| | xq | 354 / 359 | 60 / 61 |
| | xxq | 551 / 687 | 98 / 106 |
| Cyrillic 79 | qz | 172 / 178 | 76 / 74 |
| | жq | 400 / 426 | 82 / 78 |
| | жжq | 625 / 613 | 93 / 91 |
| CJK 39 | qz | 183 / 182 | 65 / 62 |
| | 中q | 280 / 290 | 70 / 69 |
| | 中中q | 398 / 396 | 83 / 80 |
| read, Latin | | 89 / 94 ms, 72,740 lines | 130 / 129, 92,780 lines |
| read, Cyrillic | | 103 / 95, 33,222 | 111 / 108, 36,191 |
| read, CJK | | 90 / 100, 46,603 | 114 / 124, 52,636 |

- A search that finds nothing takes 2.7 to 6.9 times less time, though there are more lines (the history holds more now). The longer the needle, the larger the gain: before, each column read about as many cells as the needle has.
- Reading every line through `line_at` costs about the same per line (Latin 1.2 → 1.4 µs, Cyrillic 3.1 → 3.0, CJK 1.9 → 2.2): within the noise of this machine, or the marks check per cell. It is not on a search's path any more.

`reflow_cost` (the kept history alone, as k270-bmp-1) is in the same range before and after (Latin 14.4 → 15.1 ms at 200x60, CJK 9.3 → 10.4 at 200x60, Cyrillic 6.1 → 10.2 at 320x120 in one run). The check for rows cut elsewhere walks a line's cuts only when it has several rows and as many as before.

## Bugs

### Bug 1: a re-wrap that left rows cut at the old width (an old one, from term-19's in-place re-wrap)

- **Evidence:** the marks test with a new row check (`rows_cut_at`: no row wider than the width; a row that goes on is full, or one short before a wide character) failed at 40 columns after 33: `40 columns, row 4 up of 27428 (20000 kept): 33 cells, and it goes on`. A row dump showed the line "23996 a xжa ok ok ..." (47 cells) as 33 + 14 at 40 columns. A probe on main's console (`console-k270c-before`, the same text: 47 cells at 33 columns, then 40) gave `[(33, true), (14, false), ...]` at 40, so the bug is on main too.
- **Cause:** `History::rewrap` decides from two flags whether anything moves: some line grows (more rows or bytes), some line shrinks. A line of 47 cells is two rows at 33 and two at 40, with the same bytes, so neither flag was set and the history was left as it was. The rows read back as 33 + 14 at 40 columns: a short row that goes on. Search, a double click and the text were still right, since rows are joined by logical line. But the screen showed the line cut at 33 in a 40-column window, and the next re-wrap counted from those rows.
- **Fix:** a third flag, `moves`: for a line with as many rows as before and more than one, its new cuts (`rows_of`) are compared with its rows' lengths. If any differs, the history is written again (in place: no line grows or shrinks, so either direction works).
- **Proof:** `a_line_cut_elsewhere_with_as_many_rows_is_cut_again` (47 cells, 33 → 40: rows 40 and 7). It fails on the old code (the mutant without `moves` fails it and the marks test, mutant 44). The marks test now checks every row at every width.

### Bug 2: a line whose marks did not fit the scratch (found in review, before any commit)

- **Evidence:** a review of `copy_line`. Marks are copied to the scratch's end, three words a marked cell, while the cells fill it from the start. A line of 12,000 "é" cells needs 12,000 cells and 36,000 words of marks, which is more than the scratch's 38,400.
- **Cause:** no check that the marks' area stays clear of the cells'.
- **Fix:** `copy_line` returns None when the marks would reach the cells (`.filter(|&at| at >= c)`). `rewrap` then treats the line as one it cannot wrap in place, and the kept history is moved whole to the terminal's own (k270-more-1's path for a line longer than the scratch).
- **Proof:** `a_line_whose_marks_do_not_fit_the_scratch_is_moved_not_lost`: the line, marks and all, read back after 81 and 30 columns. The mutant without the bound fails it (mutant 30).

### Bug 3: a long line read cell by cell from its start (from k270-more-1, made worse here)

- **Evidence:** `a_line_longer_than_the_budget_keeps_its_newest_part`, run at 7 columns as well as 33, 80 and 200, took 51 s.
- **Cause:** `Deep::line_cell` (each cell, for reading and search) found its chunk by walking the line's chunks from the line's start. A line of a million cells is about 15,000 chunks, so reading its rows cell by cell is quadratic. With lending, the line keeps more rows readable, which made it worse.
- **Fix:** `chunk_of` remembers the last chunk read (`hint`: line, its first cell, where it starts) and continues from it when the cell is in it or after it in the same line. Every change clears the hint (`take`, `set_budget`, `clear`, `recut`, `pop_newest`).
- **Proof:** the suite now takes 1.5-3.5 s. A wrong hint (mutant 10) fails 5 tests, and a hint kept after `take` (11) fails one.

### Bug 4: the first round of tests missed nine mistakes

- **Evidence:** of the first 44 hand mutations, 9 passed every test: `row_cap` the whole budget (9), `pop_newest` keeping the hint (12), `hides` always false (14), `cut_line` one cell short (16), a wide head not moved (18), no spare byte in `refill` (19), `marks_to_entries` not called (32), a control character kept in `Quick` (41), `set_budget` without a recut (42).
- **Cause:** the tests checked the text read back, which was right. Nothing checked the rows' lengths after a refill, the rows cap's exact value, hidden rows, the screen's marks after a resize, or control characters in the history.
- **Fix:** the tests, not the code (and one code change, below):
  - `rows_cut_at` (taken out of the border test) is now run by the refill and marks tests too;
  - the refill test has two-row coloured lines and lines of 50 wide characters starting at odd and even columns;
  - `wrapped_at` (cfg(test), reflow.rs) checks that each kept line's rows and bytes are what a re-wrap would make;
  - new tests: `the_rows_list_hides_its_oldest_rows_and_says_so`, `a_refill_leaves_the_kept_history_a_byte_to_spare`;
  - the marks test's screen line goes on from the history;
  - the quick-look test has a row with C0 and DEL cells;
  - the budget test checks a bigger budget showing hidden rows at once.
  
  The code change: a budget of 0 now empties the terminal's history, including what was lent (`set_budget`). Before, lent lines stayed under a budget of 0. The new budget-0 assertion found this.
- **Proof:** the second and third rounds: all caught but two, and those two are equivalent (Tests).

## Tests

On the host, release builds, every cargo command capped (`systemd-run --scope -p CPUQuota=400%`, nice 15).

- `console`: `cargo test --release`: **109 passed**, 4 ignored (the cost tests). The same with `--features deep`. Nine new tests (lib.rs): `a_cells_marks_are_kept_in_both_histories_and_through_every_rewrap` (30,000 lines with marks on Latin, CJK, Cyrillic and blank bases, resized to 33, 7, 120, 80 and 320, every row checked, the screen's line too), `a_rows_marks_cost_their_units_and_are_read_inside_its_list` (a row's units cut short; surrogates and marks past the BMP), `the_kept_history_is_filled_again_after_a_widening` (20 columns and back: every line, the kept history as full, as `wrapped_at` would write it, lent given back, the same through a crash), `the_quick_look_finds_what_match_at_finds` (every column of both histories, many needles: folds, marks, wide, blanks, a wrap, controls, U+FFFD), `a_new_budget_is_taken_at_once`, `a_line_whose_marks_do_not_fit_the_scratch_is_moved_not_lost`, `the_rows_list_hides_its_oldest_rows_and_says_so`, `a_refill_leaves_the_kept_history_a_byte_to_spare`, `a_line_cut_elsewhere_with_as_many_rows_is_cut_again`. Changed: `lines_scrolled_off_the_top_are_kept` and `every_character_is_kept...` (marks now kept), `the_terminal_history_keeps_to_its_budget` (no lines lost narrower; widening back gives every line; budget 0 keeps nothing), `a_line_longer_than_the_budget_keeps_its_newest_part` (at 33, 80, 7 and 200 columns).
- `cargo clippy --all-targets` in `console`, with and without `deep`: no warnings.
- `gui`: `cargo test`: 307 passed (and its other binaries). `lineedit`: 72 and 68. `gfx`: 26.
- `term`: built for x86-64 (`cargo build --release --bin term`, which checks KEPT_MARGIN at compile time) and checked for AArch64. Clippy: the three new warnings are the file's own `*(&raw const X)` idiom, the same as its other 16.
- **Hand mutations, 47, each a full `cargo test --release`.** All are caught except two equivalent ones. Mutants 0-43 were first run on the code before Bug 1's fix and the last test changes, and those that were not caught were run again after the fix:

| # | Mutation | Caught by |
|---|---|---|
| 0 | `used`: the rows counted again | a_budget_of_about_a_row..., the_terminal_history_keeps_to_its_budget |
| 1 | `take`: nothing lent | a_line_longer_than_the_budget..., the_terminal_history_keeps_to_its_budget |
| 2 | `take`: lent with no budget | the_terminal_history_keeps_to_its_budget |
| 3 | `pop_newest`: lent not given back | the_kept_history_is_filled_again_after_a_widening |
| 4 | `take`: a line's cost lent for a row that goes on | the same |
| 5 | `limit`: lent ignored | a_line_longer..., the_terminal_history_keeps_to_its_budget |
| 6 | `cut`: no rows hidden for the cap | the_terminal_history_keeps_to_its_budget |
| 7 | `hide_for`: one row too few hidden | the same |
| 8 | `cut`: a line's first rows not skipped | a_line_longer_than_the_budget_keeps_its_newest_part |
| 9 | `row_cap`: the whole budget | the_rows_list_hides_its_oldest_rows_and_says_so, the_terminal_history... (round 2) |
| 10 | `chunk_of`: the hint's first cell wrong | 5 tests |
| 11 | `take`: the hint kept | a_budget_of_about_a_row_never_panics |
| 12 | `pop_newest`: the hint kept | **not caught, equivalent**: the hint names a line index, and `take`, the only way a new line gets that index, clears it |
| 13 | `refill`: hidden rows not read again | the_terminal_history_keeps_to_its_budget |
| 14 | `hides`: never | a_new_budget_is_taken_at_once, the_rows_list_hides... (round 2) |
| 15 | `refill`: never | the_kept_history_is_filled_again..., the_terminal_history... |
| 16 | `cut_line`: a row one cell short | the marks test, the refill test (round 2) |
| 17 | `cut_line`: no lead look | the refill test |
| 18 | `cut_line`: a wide head not moved | the refill test (round 3: wide lines at odd starts) |
| 19 | `refill`: no spare byte (one check) | **equivalent alone**: the first check (the line's least cost) has the same byte. With both removed (47), caught |
| 20 | `refill`: rows not counted against HISTORY_LINES | 5 tests |
| 21 | `put_row`: marks dropped | 4 tests |
| 22 | `put_row`: PAIRS not set for a mark | the marks test, lines_scrolled_off_the_top_are_kept |
| 23 | `cell_units`: a marked base by its byte | 4 tests |
| 24 | `unit_place`: a mark not stepped over | 3 tests |
| 25 | `read_marks`: one past the end | a_rows_marks_cost_their_units... |
| 26 | `read_marks`: a surrogate kept | the same |
| 27 | `row_in`: marks not stepped over | 3 tests |
| 28 | `cell_in`: MARKED not set | 4 tests |
| 29 | `kept_marks`: a mark past the BMP kept | a_rows_marks_cost_their_units... |
| 30 | `copy_line`: marks over the cells (Bug 2) | a_line_whose_marks_do_not_fit_the_scratch... |
| 31 | `scratch_mark`: the marks' words swapped | the marks test |
| 32 | `marks_to_entries`: not called | the marks test (round 2) |
| 33 | `keep_line`: marks dropped | 3 tests |
| 34 | `place_row`: marks dropped | 2 tests |
| 35 | `shown`: no marks for the history | 3 tests |
| 36 | `Quick`: a blank past the row never starts | the_quick_look_finds_what_match_at_finds |
| 37 | `Quick`: a wide tail not stepped over | the same |
| 38 | `Quick`: past the row ruled out | 3 tests |
| 39 | `Quick`: no fold | 3 tests |
| 40 | `Deep::row_chars`: one cell off | the quick-look test |
| 41 | `Quick`: a control character kept | the quick-look test (round 2) |
| 42 | `set_budget`: no recut | a_new_budget_is_taken_at_once, the_rows_list_hides... (round 2) |
| 43 | `set_scrollback`: nothing | a_new_budget_is_taken_at_once |
| 44 | `rewrap`: rows cut elsewhere left (Bug 1) | the marks test, a_line_cut_elsewhere... |
| 45 | `rewrap`: rows cut elsewhere written backwards | **equivalent** (no line grows or shrinks: either direction writes each in place); the code was put back as it was |
| 46 | `set_budget`: 0 keeps what was lent | a_new_budget_is_taken_at_once |
| 47 | `refill`: no spare byte in either check | a_refill_leaves_the_kept_history_a_byte_to_spare |

- **Boots** (one at a time, `flock /tmp/taaj-test64.lock nice -n 19 make ...`, KVM): `make gui64-test` passed (tabs and panes, each its own history and the watch: no "would not tell its changes" line, so the watch was taken; its first boot's qemu-boot said "never saw [counter] window after the last key", which the test's checks passed over), `make aarch64-gui-test` passed (TCG), and `make boot64-test` passed (with `smp64-test` before it: the terminal asked to crash, "the text on the screen was kept: 28 lines shown again", `EXPECT_TERMINAL`). The live change of `terminal.scrollback` was not driven in a boot: no boot test sets it while the terminal runs (Testing note, by hand).

## What is still missing

- The other panes' history through a crash is still their 64 KiB slots.
- The terminal's own history is lost in a crash, by design.
- A search compares a cell's base, not its marks: "é" as e and U+0301 matches "e" (K274's row has it).
- A mark outside the BMP is dropped as its row leaves the screen (none of the fonts has one).

## The goals

The microkernel's goals: no change. This is all in user space, in the terminal's own memory. What it may hold past the budget, what the kept history lent, is bounded by the kept history's own size (`LENT_MAX`, 1.24 MiB), the rows list by a quarter of the budget, and both by the program's memory limit, as before. A narrow window no longer costs the history, so it is safe to resize. It is usable by default: nothing to set, and a change to the setting is taken at once.

## Testing note

Boot tests that cover it: `make gui64-test` (tabs and panes, each its own grid, history and watch), `make aarch64-gui-test` (the same on AArch64), `make boot64-test` (the terminal's crash: the kept history adopted, LAYOUT 16, `EXPECT_TERMINAL`).

By hand, in `make run64` (or `make gui64`), in the terminal:

| Do | You should see |
|---|---|
| `sh -c 'i=0; while [ $i -lt 60000 ]; do echo "line $i of the history"; i=$((i+1)); done'` | the lines run by |
| Make the window as narrow as it goes, then wide again; Shift+Page Up to the top (or Ctrl+Shift+F `line 0 of`) | `line 0 of the history` still at the top (before, the oldest lines were gone after a narrow window) |
| `display crash terminal` after that | the newest 20,000 lines are back (the kept history full again; before, a third fewer) |
| `printf 'cafe\314\201 \340\244\225\340\244\277\n'`, then 30 lines more so it scrolls off, then Shift+Page Up | `café कि` with the accent and the vowel sign (before: `cafe क`) |
| Ctrl+Shift+F, a word that is nowhere (`qqzz`), in the full history from the first row | `0 of 0` at once (before, a moment's wait at each key) |
| `setting set terminal.scrollback 1` while the terminal runs | `[term] scrollback: 1 MiB a pane, now` in the log, and the top of the history is a much later line at once |
| `setting set terminal.scrollback 8` | `[term] scrollback: 8 MiB a pane, now`; new lines are kept up to 8 MiB again (those dropped do not come back) |
| The first start after this update, if a terminal ran before it | `[term] the kept text is in a layout this terminal does not know (0x5447000f, not 0x54470010): starting with a blank screen`, once |
