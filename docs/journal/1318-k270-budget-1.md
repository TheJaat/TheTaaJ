# k270-budget-1 (M8, K270): a bigger scrollback - 960 KiB, a byte a character, 20,000 rows

*Journal entry · MaK-WSL, 2026-12-24. On m8-1 (6b3970017), branch term-m8-2. TheTaaJ: console (lib.rs, reflow.rs and their tests), user/src/bin/term.rs (comments only), docs/terminal.md, K270's row. No kernel change. K270's row left "a bigger budget than 768 KiB (KEPT_SIZE)" after k270-scrollback-1.*

## Why

The history (term-1, k270-scrollback-1) kept up to 5000 rows in 768 KiB: two words a row, a word a character, two words a change of look. A word a character is four bytes for what is nearly always one: a build's output, a log, a listing are ASCII. So 768 KiB held about 2400 rows of 80 plain characters, 600 of 320.

The memory is bounded from two sides:
- The first pane's grid lives in the memory init keeps for the terminal (KEPT_SIZE, 2 MiB, TheKernel's abi), with the other panes' text slots (3 x 64 KiB) and a 64 KiB margin after it (term-24's KEPT_MARGIN, a compile-time check in term.rs). After k270-scrollback-1 about 340 KiB of it was free.
- Every other pane's grid is the same struct on term's heap (PANES_MAX 4).

So the budget grows by what init's memory still had free, and every character takes the memory it needs: no bigger KEPT_SIZE, no kernel change, and a history still kept through a crash.

## What changed

- **The history is a ring of bytes** (`History::bytes`, was `words`). A row is:
  - a header word (its cells; its escapes and its changes, 10 bits each; CONTINUES);
  - its first look (a word);
  - a byte a cell: the character itself when it is ASCII or Latin-1 (U+00-7F, U+A0-FF), 0x80 for a wide character's second cell, 0x81 (ESCAPED) for any other character;
  - for each escaped cell, a word: its column above bit 21, the character below (21 bits hold any Unicode scalar);
  - for each change of look, six bytes: its column (16 bits), the look (32).

  So `row_bytes(n, escapes, changes) = 8 + n + 4 x escapes + 6 x changes`.
- **Why per cell, not per row:** a row could have been "all Latin, a byte each, else a word each". That would make a line's bytes depend on where its rows are cut. Narrowing could then shrink a line's bytes while its rows grow, and rewrap's in-place passes refuse such a history and empty it (k270-scrollback-1's Bugs 1). A cell's cost here depends on its character alone, and a change's on the line alone (k270-scrollback-1's lead rule). A line's bytes are therefore eight a row plus a constant. `reflow::layout` counts escapes the same way.
- **Reading:** `cell_at` finds an escaped character by halving the row's escapes, as it finds a look by halving its changes. `row_into` reads a row whole, in one walk. Every read is `%` the ring. A byte no character is written as (0x82-0x9F), or an escape for a column that has none, reads as U+FFFD, so memory found after a crash is read without leaving the ring.
- **HISTORY_BYTES is 960 KiB** (it was 768 KiB of words) and **HISTORY_LINES is 20,000** (5000). The grid is 1,816,312 bytes (1,559,704). In init's 2 MiB, 82 KiB stay free past the slots, more than the 64 KiB margin: term.rs's compile-time check passes. (Checked that the check bites: with the margin set to 100 KiB, `cargo check --bin term` fails with "the kept terminal layout leaves less than KEPT_MARGIN of init's kept memory free".)
- **A re-wrap reads rows whole** (`copy_line` through `row_into`), not a cell at a time (see Bugs 1).
- **LAYOUT is 13** (0x5447_000D). The first start of a terminal after the update finds its old grid in a layout it does not know, says so, and starts blank, once (term-7's rule). The other panes' slots, whose place moves with the grid's size, are cleared with it.
- **set_newest_goes_on** sets or clears a row header's CONTINUES bit: the header is four bytes of the ring now. `end_newest` (rewrap, and `CSI 2 J`) uses it.

## Measured (before and after)

`cargo test --release -- --ignored --nocapture history_capacity` (new, `reflow::capacity`): each kind of text written 80,000 times; the rows the history keeps.

| Text | Before (768 KiB) | After (960 KiB) |
|---|---|---|
| a build's lines, 36 cells, a coloured word | 5000 (the line cap) | 20,000 (the line cap) |
| plain lines of 80 | 2427 | 11,299 |
| plain lines of 320 | 612 | 3006 |
| Cyrillic, 60 letters | 3171 | 3191 |
| Devanagari, 60 letters | 3171 | 3191 |
| CJK, 39 wide characters | 2457 | 4062 |
| a look a cell, 80 | 829 | 1771 |
| `size_of::<Grid>()` | 1,559,704 bytes | 1,816,312 bytes |

Text outside Latin-1 costs what it did, about a word a character, so the bigger budget keeps the same number of its rows. Everything else is 1.6 to 4.9 times as many rows.

`reflow_cost` (a full history of 319-column lines re-wrapped to 319, 200, 80, 320):
- before: 1.5, 3.2, 3.1 and 2.6 ms, for 612, 1217, 2404 and 601 rows;
- after: 4.9, 14.7, 14.2 and 11.4 ms, for 3006, 5868, 11,202 and 2801 rows.

That is about 2.5 µs a row, as before. There are five times the rows.

## Bugs

1. **A re-wrap of a full history took up to 43 ms (a resize is many re-wraps while a window's edge is dragged).**
   - Evidence: the first version's `reflow_cost` gave 12.4, 42.9, 36.7 and 27.2 ms for the four widths: about 7.3 µs a row, three times the old cost a row.
   - Cause: `copy_line` read each cell through `cell_at`, which decodes the row's header and halves its escapes and changes for every cell. Each byte read is four `%` (`get32`), where a word was one.
   - Fix: `History::row_into` walks a row once, its escapes and changes in order, and `copy_line` takes rows whole. The cell-by-cell `line_cell` is gone, and `row_cell` is kept for the tests.
   - Proof: `reflow_cost` 4.9, 14.7, 14.2 and 11.4 ms. `every_character_is_kept_as_it_was_put_and_latin_costs_a_byte` checks `row_into` against `cell_at` cell by cell, and the mutant that walks the changes one column late fails three tests.
2. **Clearing the screen could have left the history's last row going on into it, untested.**
   - Evidence: found by mutation. The mutant that makes `set_newest_goes_on(false)` keep the CONTINUES bit (so `end_newest` does nothing) passed every test.
   - Cause: no test wrote a long line whose first row is in the history and then cleared the screen (`CSI 2 J`).
   - Fix: no code change; the code was right. A test covers it.
   - Proof: `clearing_the_screen_ends_the_line_the_history_had_going_on` fails with the mutant: the row still goes on, and a wider re-wrap would join it to the cleared screen.
3. **A byte no character is written as, read from memory after a crash, untested.**
   - Evidence: found by mutation. Dropping the `0x82..=0x9F => REPLACEMENT` arm (those bytes then read as C1 controls) passed every test.
   - Fix: no code change. `every_character_...` now writes 0x85 into a row and reads U+FFFD both ways.
   - Proof: that mutant fails it.

## Tests

- `cd console && cargo test --release`: 86 pass, 2 ignored (`reflow_cost`, `history_capacity`: timings and counts, run by hand). Before this branch: 83 pass, 1 ignored. New:
  - `every_character_is_kept_as_it_was_put_and_latin_costs_a_byte`: ASCII, DEL, NBSP, é, ÿ, 0x80, 0x9F, ж, 中, WIDE, U+10FFFF and 0x1FFFFF in one row, plain and with a look a cell. Read back exactly, by `cell` and by `row_into`. The row's bytes are `row_bytes(12, 6, changes)`. A value past 21 bits and a stray byte read as U+FFFD. A plain row of 10 is 18 bytes.
  - `a_full_history_in_every_script_is_wrapped_again_whole`: 26,666 lines mixing Latin, Latin-1, Cyrillic, Devanagari, CJK and an emoji, with colours, fill the ring (its oldest line cut). The history is re-wrapped to 33, 7, 120 and 80 columns: never refused, and the newest 300 rows' text and looks as they were.
  - `clearing_the_screen_ends_the_line_the_history_had_going_on` (Bugs 2).
  - k270-scrollback-1's oracle (`the_history_keeps_every_look_as_the_screen_had_it`) now writes é, ж and क among its words.
  - The tests that counted words (`the_history_is_bounded`, `thousands_of_lines_are_kept`, the ring-full and refusal tests) count bytes.
- Mutants, by hand (a script replacing one expression, running `cargo test --release`, putting the file back): 13 tried, all caught (11 by the first run; 2 survived and are caught by the tests of Bugs 2 and 3):
  - `byte_of`: Latin-1 escaped, or C1 taken as bytes;
  - the escape's column dropped;
  - `layout` not counting escapes;
  - `push` not counting escapes in the room it makes;
  - `cell_at`'s escape halving off by one;
  - `row_into`'s changes, and its escapes, off by one;
  - `put32` not wrapping the ring;
  - `row_leads` inverted;
  - `end_newest` doing nothing;
  - the C1 arm dropped;
  - the changes' offset with 3 bytes an escape.
- `cd lineedit && cargo test --release`: 72 and 68 pass. `cd gfx && cargo test --release`: 26 pass. These are the crates that use console.
- `RUSTC_BOOTSTRAP=1 cargo clippy --release --all-targets` in console: no warnings. In user/, `cargo clippy --release --bin term`: the same warnings as m8-1's term (counted and diffed, identical). `cargo check --release --target aarch64-unknown-none --bin term` builds.
- The fuzz target (`fuzz/src/bin/terminal.rs`) uses only the Grid's API and HISTORY_LINES, both unchanged in form. It was not built or run here: a full test was running on this machine.
- **Not booted.**

## What is still missing

- Text outside Latin-1 costs a word a character, as before. A two-byte form for the rest of the BMP would double those rows, but it needs a second class of byte and the same per-cell cost rule.
- A budget set per window from the settings. The grid is a fixed struct in init's memory, the same for every pane, and the bytes it can grow by in that memory are all used now (82 KiB stay free, 64 KiB must). Going further needs a bigger KEPT_SIZE (TheKernel's abi, 2 MiB init keeps for every terminal) or a second history on term's heap that is not kept through a crash. Either is a decision for the user.
- The other panes' history through a crash is still what fits in their 64 KiB text slots (term-28).

## The goals

The microkernel's goals: no change. This is the terminal's own model, in user space. Its memory is fixed and bounded at build time (a compile-time check), and nothing found after a crash is read outside the ring. Usable by default: a long build's whole output is kept with nothing to set.

## Testing note

Not booted. Boot tests that cover it: `make boot64-test`, `boot64-uefi-test` and `intremap64-test` (the terminal's crash: the first pane's grid, with this history, adopted by the new terminal; `EXPECT_TERMINAL`), and `make gui64-test` (tabs and panes, each its own grid).

By hand, in `make run64` (or `make gui64`), in the terminal:

| Do | You should see |
|---|---|
| `sh -c 'i=0; while [ $i -lt 15000 ]; do echo "line $i of the history"; i=$((i+1)); done'` | the lines run by |
| Shift+Page Up until it stops (or Ctrl+Shift+F `line 0 of`) | the top is `line 0 of the history`: all 15,000 kept (before, the last 5000) |
| `ls /bin` a few times, then scroll back over it | the names in the colours they had |
| Make the window narrower and wider, or Ctrl+Shift+D to split | the lines wrap again, whole; `line 0 of the history` still at the top |
| The first start after this update, if a terminal ran before it | `[term] the kept text is in a layout this terminal does not know (0x5447000c, not 0x5447000d): starting with a blank screen`, once |
| `display crash terminal` | the terminal comes back with its whole history |
