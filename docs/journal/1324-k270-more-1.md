# k270-more-1 (M8, K270): a second history in the terminal's own memory - past init's 2 MiB

*Journal entry · MaK-WSL, 2026-12-24. On k270-bmp-1 (3985e8ddf), branch k270-more-1. TheTaaJ: console (a new `deep.rs`; lib.rs, reflow.rs and their tests; a `deep` feature), gui (`terminal.rs`: the setting), user (term.rs: each pane's history; Cargo.toml), docs/terminal.md, K270's row. No kernel change. K270's row left "more than init's kept memory allows (a bigger KEPT_SIZE, or a second, unkept history on term's heap: the user's decision)"; the user's decision, 2026-12-24: the second history.*

## Why

The history lives in the grid, and the first pane's grid lives in the memory init keeps for the terminal, so it outlives a crash. That memory is 2 MiB (KEPT_SIZE), and after k270-budget-1 it is full: 960 KiB of history, 11,299 plain rows of 80. Many terminals keep 10,000 lines or more, and a long build's output is more than that.

The user's decision: the newest 2 MiB stay where they are, kept through a crash, and a second, larger history goes in the terminal's own memory (its heap). That one is lost in a crash: the oldest lines are what a crash loses.

## The design

- **Rows that leave the kept history go to the second one** (`console::Deep`, one a pane), not away. A row is copied whole, in the same form (`put_row`'s: header, first look, a byte a cell, UTF-16 units, changes), so nothing is converted. Only its looks are settled, by `settled`: a 24-bit colour becomes the nearest of the 256, and a link becomes plain text in the link's colour. The colour slots and link entries those looks name are the grid's, and may name another colour or address later. Without settling, an old row would change colour, or point at another link. The kept history does the same when slots run short (`collect_colours`, `forget_link`), so this is not a new kind of loss.
- **It keeps logical lines.** A line is the rows it scrolled off as (its chunks), one after another, at whatever width they had. What a reader sees is rows at the width the kept history is wrapped at. `set_width` cuts each line again, greedily, as `reflow::rows_of` does. A plain line's rows are counted (from `k x width`). A line with a wide character is walked by its cell bytes (`wide_cuts`: a head and its WIDE_BYTE tail never part). The cut positions are a list of (line, first cell), 8 bytes a row. **A resize copies nothing in it**: re-wrapping 8 MiB in place, as the kept history does, would take about 100-200 ms at its 2.5 µs a row. Cutting again takes 2-30 ms (Measured).
- **One history to read.** `Grid::history_len` is the kept history's rows plus the second one's. `history_cell`, `history_continues` and `history_line_len` read row `back` from whichever holds it. Everything that reads the history goes through them: scrolling (`shown`, `view`), search and a double click's word (`line_at`, `goes_on`), links (`shown_link`). Term needed no change to see it.
- **A re-wrap handles both** (`Grid::reflow`):
  1. If the second history's newest line goes on into the kept one (a line that was scrolling out as the window was resized), the kept history's rows of that line are moved to the second one first (`hand_over_open_line`). The line is then whole in one place and is cut there, with no short row where the two meet. A line longer than the whole kept history is moved whole and goes on from there onto the screen.
  2. The kept history is re-wrapped in place, as before. The lines it drops for room go to the second history (`rewrap`'s `spill`), where before they were lost. A history it cannot re-wrap safely (a line longer than the scratch, or memory after a crash that grows and shrinks at once) is moved there whole, where before it was emptied.
  3. The second history is cut again at the new width.
- **The budget** is everything it holds: the rows' bytes, 16 bytes a line, 8 a row (`Deep::used`). The default is 8 MiB a pane (`console::DEEP_BUDGET`). That is about 95,000 plain lines of 80 (87,000 counted with the kept history's limits; Measured). A terminal's usual scrollback is a few thousand to a hundred thousand lines, and the default holds a long build's whole output. Four panes take at most 32 MiB. The setting `terminal.scrollback` (MiB a pane, 0 for none, at most 256; `gui::terminal::read_scrollback`, read when the terminal starts, like the zoom) changes it. A value that is not a number gives the default and is logged. The oldest lines are dropped to stay within the budget. A single line longer than the budget (output with no newline) is not dropped whole: its oldest chunks go, a quarter of the budget at a time, so its newest part stays.
- **Memory pressure.** The lists grow by `try_reserve_exact` (doubling, the bytes to at most 1.25 times the budget, compacted when half of a list or more is dropped rows). Before growing, the terminal's guard is asked (`Deep::set_guard`, term's `room_for`). In TheTaaJ a program's pages count when touched, and a program past its memory limit is ended then, not refused (user/src/allocator.rs), so `try_reserve` alone would not say no. The guard says no unless a sixteenth of the limit, and at least 4 MiB, stays free after. Either way, a no drops the oldest lines and tries again. With nothing left to drop, the row is lost, as it was before this history. It never fails and never panics.
- **A crash keeps the kept history only.** The grid holds a link to its `Deep` (`DeepLink`, a pointer: the grid lives in init's memory as plain numbers, so it cannot hold a borrow). `adopt` and `reset` forget the link before anything reads it, so a new terminal never follows the dead one's pointer. Term attaches a new, empty `Deep` to each pane (`attach_deep`, after the grid is adopted or reset). `Grid::attach` is `unsafe`: the `Deep` must stay where it is and be reached only through the grid. Term keeps it in a `Box` in the pane, and the pane's `Drop` detaches it before it goes, since the first pane's grid outlives the pane in init's memory. LAYOUT is 15: the link is a new field at the grid's end (8 bytes; 82 KiB of init's memory still free, more than the 64 KiB margin, and term.rs's check passes).
- **Per pane:** every pane, the first and the others, gets its own `Deep` with the same budget. The other panes' text through a crash is still what their 64 KiB slots hold (term-28): their grids were never in init's memory, so the second history changes nothing there.
- **CSI 3 J** (`clear`) empties both. **CSI 2 J** ends the history's newest line, in the second history when the kept one is empty.
- **The kernel's console** has no heap: `Deep` is behind the `deep` feature (and the tests). Without it the grid has the link field, always null, and reads as before. Only `user` turns it on.
- **One reading of the row form for both** (`Store`): the kept ring's bytes (each index `%` its size) and a slice in `Deep` (no `%`). `cell_in` and `row_in` (what `History::cell_at` and `row_into` were) read either. The kept history's re-wrap and read times are the same as k270-bmp-1's (Measured).

## Measured

Host, release build, during a full test on another tree (every cargo command at CPUQuota=100%, nice 19: noisy).

`history_capacity` (each kind of text written until the history stops growing; the rows there are to scroll back through):

| Text | the kept history (960 KiB) | with the terminal's own (8 MiB) |
|---|---|---|
| a build's lines, 36 cells, a coloured word | 20,000 (its line cap) | 134,912 |
| plain lines of 80 | 11,299 | 86,872 |
| plain lines of 320 | 3006 | 26,905 |
| Cyrillic, 60 letters | 5228 | 44,796 |
| Devanagari, 60 letters | 5228 | 44,796 |
| CJK, 39 wide characters | 5994 | 50,614 |
| a look a cell, 80 | 1771 | 16,259 |
| `size_of::<Grid>()` | 1,816,320 bytes (8 more: the link) | |

`deep_cost` (`reflow::deep_cost`, ignored, `cargo test --release -- --ignored --nocapture deep_cost`): a pane filled until its history stops growing (the kept 960 KiB and an 8 MiB history of its own), then resized in turn. A resize's time is `Grid::resize`'s whole: the hand-over, the kept history re-wrapped, the overflow moved, the second history cut again, the screen. Two runs; the second in brackets.

| Text | 200x60 | 80x24 | 33x24 | 320x120 | 80x24 again | rows in all, before → after |
|---|---|---|---|---|---|---|
| Latin, 79 a line | 6.0 (5.0) ms | 5.1 (4.0) | 17.1 (12.7) | 9.2 (7.7) | 3.2 (2.5) | 86,872 → 72,716 |
| Cyrillic, 79 | 3.0 (4.7) | 2.1 (2.5) | 7.8 (7.0) | 6.5 (6.1) | 2.0 (1.9) | 35,196 → 33,198 |
| CJK, 39 wide | 21.6 (25.6) | 21.5 (21.8) | 31.4 (34.0) | 26.9 (31.3) | 32.4 (19.5) | 50,614 → 46,579 |

- At 33 columns the rows are 218,149 (Latin): each line takes three. Their 8 bytes a row count against the budget, so the oldest lines go. Back at 80 they do not return (What is still missing).
- CJK costs the most: a line with a wide character is walked, cell by cell, to find where its rows start. A plain line's rows are counted.
- Before this branch, a resize took 2-16 ms with the kept history alone (`reflow_cost`, this run: Latin 3.5-16.5 ms, Cyrillic 2.0-8.0, CJK 2.7-12.6; the same code as k270-bmp-1, in its range). The cost added is the second history's cut, at most about 20 ms on the host, paid once per batch of resize events (term-19).

Reading every cell of every line, through `Grid::line_at` (what search reads), and a search that finds nothing (`Grid::count`, term's match count as a search is typed: one pass over it all):

| Text | lines | read every cell | a search finding nothing |
|---|---|---|---|
| Latin, 79 | 72,740 | 82-107 ms | 122 ms |
| Cyrillic, 79 | 33,222 | 80-102 ms | 170 ms |
| CJK, 39 | 46,603 | 82-93 ms | 195 ms |
| the kept history alone (`read_cost`, as k270-bmp-1) | 1138-3126 | 15-28 ms | |

A search's time grows with the history, as it must. A search that finds nothing in a full 8 MiB history takes up to 0.2 s on the host (the count stops at 999 matches, so a search that matches often is cheaper). What is still missing has this.

## Bugs

### Bug 1: dropping the terminal's own history's only line before deciding to go on from it (found in review, before any commit)

- **Evidence:** a hand check of `Deep::take` with a budget of about one row. The first version decided whether a row goes on from the newest line (`extends`, from `open()`) before making room. Making room may drop the oldest line, and when that is the only line, and it is open and one chunk long, it is the very line `extends` meant. Then `self.lines.len() - 1` underflowed: a panic in a debug build, a wild index in a release one. The terminal would have crashed on a long line with a tiny budget (`terminal.scrollback` of 1 MiB and a line of more than a quarter of it).
- **Cause:** a decision taken on state that the next step changes.
- **Fix:** `extends` is decided inside the loop that makes room, after each drop (`let extends = loop { let extends = self.open(); ... }`).
- **Proof:** `a_budget_of_about_a_row_never_panics` takes a grid's rows into budgets of 100-400 bytes (a row is 8 + its cells). The mutant that takes `extends` before the loop again fails it (mutant 0 below); with the fix it passes.

### Bug 2: tests that did not catch real mistakes (the first round of hand mutations)

- **Evidence:** of the 30 hand mutations, 8 passed every test in the first round: no wide flag set (`HAS_WIDE`), a wide character cut as one cell, `byte0` not moved when a line is dropped, a long line never trimmed by a quarter, rows not counted in `used`, a kept history that cannot be re-wrapped not moved, no hand-over of the line where the two meet, and `set_width` not keeping the budget.
- **Cause:** the tests checked the text read back, and the text happened to be right. The border test read only the first 2000 rows of the second history; the budget tests never narrowed; no test had a line longer than the scratch, or a line across the border at a resize that widens.
- **Fix:** the tests, not the code:
  - the border test checks every row of both histories at each width: none wider than the width; one that goes on is full, or one short before a wide character; none starts with a tail;
  - the budget tests narrow to 7 columns, check that the budget is kept and that `used` counts every row, and check that a filled history stays filled (no dropping it all at once);
  - new: `a_kept_history_that_cannot_be_wrapped_again_is_moved_not_lost` and `a_line_where_the_two_histories_meet_is_moved_whole`.
- **Proof:** the second round: all 30 caught (Tests).

### Not a bug, measured: a crash with the link kept

The mutation that leaves the link in place when a grid is adopted (`adopt` not forgetting it) fails `a_crash_keeps_the_kept_history_only`, and then a later test (`no_bytes_make_it_panic`) dies with SIGSEGV: the pointer of a history that is gone. That is what the line in `adopt` is for.

## Tests

All on the host, release builds, every cargo command capped (CPUQuota=100%, `-j 1`, nice 19), as a full test was running on this machine. Nothing booted.

- `console`: `cargo test --release`: 100 passed, 4 ignored (the cost tests). The same with `--features deep`. 11 new tests (lib.rs): `the_history_past_the_kept_one_reads_as_one`, `lines_across_the_border_are_wrapped_again_whole`, `the_terminal_history_keeps_to_its_budget`, `no_memory_drops_the_oldest_lines_not_the_terminal`, `a_crash_keeps_the_kept_history_only`, `a_line_longer_than_the_budget_keeps_its_newest_part`, `a_kept_history_that_cannot_be_wrapped_again_is_moved_not_lost`, `a_line_where_the_two_histories_meet_is_moved_whole`, `a_budget_of_about_a_row_never_panics`, `clearing_the_history_clears_both_and_ends_the_line`, `a_row_leaving_the_kept_history_keeps_its_looks_settled`.
  - continuity: 50,000 lines read back as one history, in order, across the border;
  - re-wrap: 30,000 lines of mixed looks, wide characters and long lines at 33, 7, 120, 80 and the most columns, compared with what was written;
  - budget: budgets of 0, 4096, 64 KiB and 300 KiB;
  - allocation failure: the heap refusing past 0, 1, 20,000 and 200,000 bytes, and a guard that always says no;
  - crash: only the kept history read after `adopt`, the link forgotten.
- Ignored, run by hand: `deep_cost`, `history_capacity`, `reflow_cost`, `read_cost` (Measured).
- `gui`: `cargo test` (as the Makefile runs it): 307 passed (and its other test binaries, 25), with the new `the_scrollback_setting_is_read_never_refused`.
- `lineedit`: 72 and 68 passed. `gfx`: 26 passed (they use `console`).
- `cargo clippy --all-targets` in `console`, with and without `deep`: no warnings. `term` (`user`): the same 18 lines of warnings as without this branch, none new.
- `term` built for x86-64 (`cargo build --release --bin term`, which checks KEPT_MARGIN at compile time) and checked for AArch64 (`cargo check --target aarch64-unknown-none`).
- **Hand mutations: 30, all caught** (the second round, each a full `cargo test --release`; Bug 2 has the first):

| # | Mutation | Caught by |
|---|---|---|
| 0 | `take`: whether it goes on decided before making room (Bug 1) | a_budget_of_about_a_row_never_panics |
| 1 | `take`: the first look not settled | a_row_leaving_the_kept_history_keeps_its_looks_settled |
| 2 | `take`: the changes not settled | the same |
| 3 | `take`: HAS_WIDE never set | lines_across_the_border_are_wrapped_again_whole |
| 4 | `wide_cuts`: a wide character one cell | the same |
| 5 | `cut`: one row too many at a full row | lines_across..., the_terminal_history_keeps_to_its_budget, ... |
| 6 | `continues`: an open line ignored | a_line_longer_than_the_budget..., clearing_the_history... |
| 7 | `row`: a row one cell too long | a_budget_of_about_a_row..., a_line_longer..., ... |
| 8 | `drop_oldest`: `byte0` not moved | the_terminal_history_keeps_to_its_budget |
| 9 | `drop_oldest`: a long line never trimmed by a quarter | a_line_longer_than_the_budget_keeps_its_newest_part |
| 10 | `compact`: lines' starts not moved | a_budget_of_about_a_row..., no_memory_drops... |
| 11 | `compact`: rows' lines not moved | the same |
| 12 | `used`: rows not counted | the_terminal_history_keeps_to_its_budget |
| 13 | `history_len`: the second history not added | a_crash_keeps..., a_line_longer..., ... |
| 14 | `history_cell`: one row off | a_line_longer..., a_row_leaving..., ... |
| 15 | `push`: a dropped row not moved | a_crash_keeps..., a_line_longer..., ... |
| 16 | `rewrap`: the lines it drops not moved | lines_across_the_border_are_wrapped_again_whole |
| 17 | `reflow`: a history it cannot re-wrap not moved | a_kept_history_that_cannot_be_wrapped_again_is_moved_not_lost |
| 18 | `reflow`: no hand-over | a_line_where_the_two_histories_meet_is_moved_whole |
| 19 | `reflow`: the second history not cut again | lines_across_the_border_are_wrapped_again_whole |
| 20 | `adopt`: the link kept | a_crash_keeps_the_kept_history_only (then SIGSEGV) |
| 21 | CSI 2 J: the line not ended in the second history | clearing_the_history_clears_both_and_ends_the_line |
| 22 | CSI 3 J: the second history not cleared | the same |
| 23 | `settled`: a link kept | a_row_leaving_the_kept_history_keeps_its_looks_settled |
| 24 | `settled`: a 24-bit colour kept | the same |
| 25 | `room`: the heap's no ignored | no_memory_drops_the_oldest_lines_not_the_terminal |
| 26 | `room`: the guard ignored | the same |
| 27 | `take`: no memory loses the row and drops nothing | the same |
| 28 | `cell_bytes`: the line's first cell ignored | lines_across_the_border_are_wrapped_again_whole |
| 29 | `set_width`: the budget not kept after | a_budget_of_about_a_row_never_panics |

- Not run: no boot (a full test was running), so neither term's settings reading nor the guard ran in TheTaaJ; `read_scrollback` is tested on the host.

## What is still missing

- The other panes' history through a crash is still their 64 KiB slots.
- The second history is lost in a crash, by design. A history that outlives the terminal would need init to keep more (a bigger KEPT_SIZE), which the user chose not to do.
- A narrower window counts more rows against the budget. The oldest lines that no longer fit go, and do not come back when it widens again. The kept history is not refilled from the second one either (it has room after a widening). Neither loses anything a reader sees at the time of the resize, beyond the oldest lines the budget drops.
- A cell's marks (combining characters) are still dropped as the row scrolls off, as before K270's steps.
- `terminal.scrollback` is read when the terminal starts. A change takes effect at the next start.
- A search in a full 8 MiB history that finds nothing takes up to 0.2 s on the host (Measured), more on a slow machine; it is one pass, as before, over more text.

## The goals

The microkernel's goals: no change. This is the terminal's own memory, in user space, bounded by a budget the user sets and by the program's memory limit; nothing in init or the kernel grows. What outlives a crash is what did before. Usable by default: 8 MiB a pane, about eight times the rows, with nothing to set.

## Testing note

Not booted. Boot tests that cover it:
- `make boot64-test` (the terminal's crash: the first pane's grid adopted by the new terminal, its link forgotten; `EXPECT_TERMINAL`);
- `make gui64-test` (tabs and panes, each its own grid and history);
- `make mode-test` (a change of display mode: both histories wrapped again at the new width).

By hand, in `make run64` (or `make gui64`), in the terminal:

| Do | You should see |
|---|---|
| `sh -c 'i=0; while [ $i -lt 60000 ]; do echo "line $i of the history"; i=$((i+1)); done'` | the lines run by |
| Shift+Page Up until it stops (or Ctrl+Shift+F `line 0 of`) | the top is `line 0 of the history`: all 60,000 kept (before, the last 20,000: the kept history's line cap) |
| Make the window narrower and wider, or Ctrl+Shift+D to split | the lines wrap again, whole, `line 0 of the history` still at the top |
| `display crash terminal` | the terminal comes back with the newest part of the history, the last 20,000 lines (the kept history's line cap); the older ones are gone |
| `setting set terminal.scrollback 0`, `display crash terminal` (it reads the setting as it starts), then the loop again | the top is about `line 40000 of the history`: the kept history alone (its 20,000-line cap) |
| The first start after this update, if a terminal ran before it | `[term] the kept text is in a layout this terminal does not know (0x5447000e, not 0x5447000f): starting with a blank screen`, once |
