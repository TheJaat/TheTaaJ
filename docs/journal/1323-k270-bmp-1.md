# k270-bmp-1 (M8, K270): the rest of the BMP in two bytes - more history for Cyrillic, Devanagari, CJK

*Journal entry · MaK-WSL, 2026-12-24. On night-r5-1 (013c56872), branch k270-bmp-1. TheTaaJ: console (lib.rs, reflow.rs and their tests), docs/terminal.md, K270's row. No kernel change, no change to term.rs (the grid's size is the same). K270's row left "a two-byte form for the rest of the BMP" after k270-budget-1.*

## Why

k270-budget-1 kept ASCII and Latin-1 at a byte a character. Any other character was a byte and a word: the word held its column (11 bits) and the character (21 bits), so an escaped cell could be found by halving the row's list. That is five bytes for every Cyrillic, Greek, Devanagari, Chinese or box-drawing character, and its table showed it: 60 Cyrillic letters kept 3191 rows, the same as in 768 KiB of words, and CJK 4062. Nearly all of that text is in the Basic Multilingual Plane, whose characters are 16 bits.

The rule k270-budget-1 chose has to stay: a character's cost depends on the character alone, never on its row. Then a line's bytes are eight a row plus a constant, and rewrap's in-place passes (narrower backwards, wider forwards) never meet a line whose bytes shrink while its rows grow (k270-scrollback-1's Bugs 1).

## What changed

- **A row's escaped characters are UTF-16, in column order, without columns.** A row is:
  - a header word: its cells (10 bits), the UTF-16 units of its escaped characters (11 bits: two a cell at most), its changes of look (9 bits: MAX_COLUMNS is 320), PAIRS (bit 30), CONTINUES (bit 31);
  - its first look (a word);
  - a byte a cell, as before: the character for ASCII and Latin-1, 0x80 for a wide character's second cell, 0x81 (ESCAPED) for any other character;
  - the escaped characters' units, two bytes each: one for a character of the BMP, a surrogate pair (two) for one past it;
  - six bytes a change of look, as before.

  So `row_bytes(n, units, changes) = 8 + n + 2 x units + 6 x changes`. A cell costs `1 + 2 x units_of(c)`: 1 for ASCII and Latin-1, 3 for the rest of the BMP (5 before), 5 past it (as before).
- **What is not a character is kept as U+FFFD**, one unit: a surrogate's code point, anything past U+10FFFF, a marked cell whose entry is gone. Only a grid found after a crash has one in a cell. A surrogate is never written as a unit of its own, so the list is always well-formed UTF-16 when this code wrote it. (k270-budget-1 kept any value up to 21 bits, so 0x1FFFFF read back as itself. Now it reads as U+FFFD.) `units_of` counts U+FFFD's one unit for such values, so `layout` and `put_row` agree on them.
- **Finding an escaped cell (`cell_at`):** its place in the list is the count of ESCAPED bytes before it in the row. `count_byte` counts them a slice of the ring at a time (one slice, or two where the row wraps the ring's end), so the compiler can count many at once. In a row without a surrogate pair each escaped cell is one unit, and that count is its unit. In a row with one, the header's PAIRS bit says so, and the list is walked a character at a time (`unit_char`).
- **Reading a row whole (`row_into`):** walks the list with the cells, a character per ESCAPED byte, so a re-wrap costs a row what it did.
- **Memory after a crash:** `unit_char` never reads past the header's units: a cell past the list's end, a high surrogate whose low half is past the end or missing, and a lone low half all read as U+FFFD. A header whose units say more than two a cell is cut to two a cell (`row_shape`). A list holding a pair that the header's PAIRS does not mention gives a different character from the row's own list, but nothing from outside it.
- **LAYOUT is 14** (0x5447_000E). The first start of a terminal after the update finds its old grid in a layout it does not know, says so, and starts blank, once (term-7's rule), as k270-budget-1 did. The grid's size is the same (`HISTORY_BYTES` and `HISTORY_LINES` unchanged): 1,816,312 bytes. In init's 2 MiB, 82 KiB stay free past the slots, more than the 64 KiB margin, so term.rs's compile-time check holds unchanged.
- `reflow::layout` counts units through `units_of`, as `put_row` writes them.
- New cost tests: `reflow_cost` now measures Latin, Cyrillic and CJK histories (it measured Latin only), and `read_cost` (new, ignored) reads every cell of a full history through `line_at`, as term's search does a line at a time.

## Measured (before and after)

On this machine, during a full test on another tree: every cargo command at CPUQuota=100%, nice 19. The timings are noisy; each was run twice or more, and the numbers below are typical.

`cargo test --release -- --ignored --nocapture history_capacity` (each kind of text written 80,000 times; the rows the history keeps):

| Text | k270-budget-1 | k270-bmp-1 |
|---|---|---|
| a build's lines, 36 cells, a coloured word | 20,000 (the line cap) | 20,000 (the line cap) |
| plain lines of 80 | 11,299 | 11,299 |
| plain lines of 320 | 3006 | 3006 |
| Cyrillic, 60 letters | 3191 | 5228 |
| Devanagari, 60 letters | 3191 | 5228 |
| CJK, 39 wide characters | 4062 | 5994 |
| a look a cell, 80 | 1771 | 1771 |
| `size_of::<Grid>()` | 1,816,312 bytes | 1,816,312 bytes |

A row of 60 Cyrillic letters is 188 bytes, not 308: 1.64 times as many rows. A row of 39 CJK characters is 164 bytes, not 242: 1.48 times. Latin is unchanged.

`reflow_cost` (a full history of 319-column lines re-wrapped to 319, 200, 80 and 320 columns):

| History | k270-budget-1 | k270-bmp-1 |
|---|---|---|
| Latin | 6.0, 17.8, 17.6, 13.8 ms (3006, 5868, 11,202, 2801 rows) | 3.4-7.1, 11.5-23.4, 11.7-22.7, 9.1-16.0 ms (the same rows) |
| Cyrillic | 2.1, 5.9, 5.9, 4.9 ms (613, 1220, 2416, 604 rows) | 1.9-2.8, 6.3-10.2, 6.1-9.9, 5.1-8.2 ms (1018, 2020, 3975, 994 rows) |
| CJK | 3.6, 11.6, 11.9, 10.3 ms (1021, 2026, 3987, 997 rows) | 2.4-4.8, 7.8-14.8, 9.6-14.8, 6.2-12.8 ms (1526, 3015, 5886, 1472 rows) |

A re-wrap still costs about 2-3 µs a row. The Cyrillic and CJK histories hold more rows now, so they take longer, but less than the Latin one, which is the worst case and is unchanged (12-23 ms at 80 columns over the runs, 17.6 ms in the one baseline run: the machine's load, not the code - Latin rows take the same path as before).

`read_cost` (every cell of every line, `line_at`):

| History | k270-budget-1 | k270-bmp-1 |
|---|---|---|
| Latin | 26 ms, 3126 lines | 19-23 ms, 3126 lines |
| Cyrillic | 14 ms, 733 lines (19 µs a line) | 25-40 ms, 1138 lines (22-35 µs a line) |
| CJK | 12 ms, 1141 lines (11 µs a line) | 21-29 ms, 1646 lines (13-18 µs a line) |

Reading a cell at a time costs more for text outside Latin-1 (see Bugs 1): about 1.2-1.8 times a line. A search over a whole full history of Cyrillic takes 25-40 ms, not 14, for 1.55 times the lines.

## Bugs

1. **Reading a history of Cyrillic a cell at a time took 3.5 times as long a line (the first version).**
   - Evidence: the first version's `read_cost` gave 67-69 ms for 1138 Cyrillic lines (59 µs a line, 19 before) and 53-55 ms for 1646 CJK lines (33 µs, 11 before). Term's search reads every line this way, through `line_at`.
   - Cause: `cell_at` decided whether a row's units were one a cell by counting all its ESCAPED bytes, before the cell and after it. That is a whole row's bytes scanned for every escaped cell read.
   - Fix: PAIRS, a header bit `put_row` sets when one of the row's characters is a surrogate pair. Without it the count before the cell is the place. The header had room: the changes' count needs 9 bits, not 10 (MAX_COLUMNS is 320; a compile-time check).
   - Proof: `read_cost` gives 25-40 ms and 21-29 ms. A mutant that ignores PAIRS (always takes the count as the place) fails both new tests.
2. **Four wrong reads survived the first tests, three of them of memory after a crash (found by mutation).**
   - Evidence: the first round of mutants (see Tests) left four alive:
     - `unit_char` pairing a high surrogate with the unit past the list's end (`i + 1 <= units` for `i + 1 < units`);
     - a lone surrogate taking two units, not one;
     - `changes_at` (used by `looks`, `map_attrs` and `row_leads`) placing the changes one byte a unit early;
     - `count_byte` dropping the slice after the ring's end. A row across the end would then find its escaped cells at the wrong units, in a history this code wrote.
   - Cause: the first crash test broke the list in place, one change after another, so each later check read a list that earlier changes had made. Its units were never cut right in a pair. No test read a row's looks through `changes_at` when the row had escaped characters, and no test read a row of escaped cells by `cell_at` across the ring's end.
   - Fix: no code change; the code was right. `a_rows_escaped_characters_read_from_any_units_stay_inside` now starts from a fresh row for each break and checks every cell, both ways. It cuts the units to 3 (中 just past the end) and to 2 (😀's low half past it). `every_character_...` checks the looks `looks` finds after the units. It also writes a row of 24 Cyrillic and ASCII cells starting 1, 5, 9, 12, 13 and 30 bytes before the ring's end (the header, the first look, the cells and the units each across it), read by `cell` and `row_into`.
   - Proof: all four mutants fail now (see Tests).

## Tests

- `cd console && cargo test --release`: 89 pass, 3 ignored (`reflow_cost`, `read_cost`, `history_capacity`: timings and counts, run by hand). Before this branch: 88 pass, 2 ignored. New or changed:
  - `every_character_is_kept_as_it_was_put_and_latin_costs_a_byte` (changed): one row with every edge of the forms: U+007F, U+00A0, U+00FF | U+0100, C1 0x80 and 0x9F, a lone combining mark, ж, 中 and its WIDE, U+D7FF | U+E000 (either side of the surrogates), U+FFFF | U+10000, 😀 and its WIDE, U+10FFFF, U+FFFD. It is read back exactly, by `cell` and by `row_into`, plain and with a look a cell. Its bytes are `row_bytes(20, 16, changes)`, and its looks are as `looks` finds them. A row of 320 cells, two in three BMP characters from U+0100 to U+D7FF and the rest ASCII, reads back at every column with no PAIRS. Surrogate code points (U+D800, DBFF, DC00, DFFF), 0x110000, 0x1FFFFF and a marked value read back as U+FFFD, one unit each (never written as a surrogate). Through the screen, "e" plus a combining acute keeps its base (marks dropped, as before), and a lone mark, 中, 😀 and ж keep their cells, at `row_bytes(6, 5, 0)`. The C1 byte and the plain-line checks are kept from k270-budget-1.
  - `a_rows_escaped_characters_read_from_any_units_stay_inside` (new): a row of ж, 😀, 中, z and U+10FFFF, read with its pair walked. Then broken, each time from a fresh row: PAIRS lost; 😀's low half overwritten; a lone low half; the units cut to 3 and to 2; units said past two a cell. Every cell is checked by `cell_at` and `row_into` alike, and each reads U+FFFD or a character from the row's own list.
  - `a_full_history_in_every_script_is_wrapped_again_whole` (k270-budget-1's, unchanged): Latin, Latin-1, Cyrillic, Devanagari, CJK and an emoji, with colours, filling the ring and re-wrapped to 33, 7, 120 and 80 columns. It is never refused, and the newest rows are as they were. It passes with the units' sizes.
- Mutants, by hand (a script replacing one expression, running `cargo test --release`, putting the file back): 22 tried, all caught at the end (18 in the first round; 3 more after the first crash test's rework; the last, `count_byte`'s second slice, after the ring's-end rows; Bugs 2):
  - `units_of`: a pair counted as one unit, or Latin-1 not a byte;
  - `row_bytes` at a byte a unit; `layout` counting a pair as one unit;
  - PAIRS never set, or ignored by `cell_at`;
  - `cell_at`'s unit one late, its walk one short, its count one cell long;
  - a pair's low half decoded one off; `unit_char` reading at the list's end, or pairing past it, or a lone surrogate taking two;
  - `count_byte`'s second slice dropped;
  - `row_into` not moving on in the list;
  - `row_shape` holding units to one a cell;
  - what is not a character written as U+10000 (two units, where `units_of` counts one);
  - `changes_at`, and `cell_at`'s changes, a byte a unit early;
  - `put16` writing its bytes swapped;
  - `row_into`'s units, and `put_row`'s changes, a byte off.
- `cd lineedit && cargo test --release`: 72 and 68 pass. `cd gfx && cargo test --release`: 26 pass. These are the crates that use console.
- `RUSTC_BOOTSTRAP=1 cargo clippy --release --all-targets` in console: no warnings. In user/, `cargo clippy --release --bin term`: the same 38 warning lines as without this branch's console (the console changes stashed and clippy run again: the warnings and their places diffed, identical; none in console).
- In user/: `cargo build --release --bin term` (x86-64) builds, and `cargo check --release --target aarch64-unknown-none --bin term` passes. (Not `make user64` or `make user-aarch64`: the narrower commands, as k270-budget-1, while the full test ran.)
- The fuzz target (`fuzz/src/bin/terminal.rs`) uses only the Grid's API, unchanged. It was not built or run here: a full test was running on this machine.
- **Not booted.**

## What is still missing

- More than init's kept memory allows (a bigger KEPT_SIZE, or a second, unkept history on term's heap): the user's decision, as k270-budget-1 left it.
- The other panes' histories through a crash beyond their 64 KiB text slots (term-28).
- A cell's marks (combining characters after its base) are still dropped as the row scrolls into the history, as before K270's steps.

## The goals

The microkernel's goals: no change. This is the terminal's own model, in user space. Its memory is the same fixed size, checked at build time, and nothing found after a crash is read outside the ring or outside a row's own list. Usable by default: text in any script keeps more of its history with nothing to set.

## Testing note

Not booted. Boot tests that cover it:
- `make boot64-test` (the terminal's crash: the first pane's grid, with this history, adopted by the new terminal; `EXPECT_TERMINAL`);
- `make gui64-test` (tabs and panes, each its own grid);
- `make mode-test` (the terminal through a change of display mode: the text wrapped again at the new width).

By hand, in `make run64` (or `make gui64`), in the terminal:

| Do | You should see |
|---|---|
| `sh -c 'i=0; while [ $i -lt 12000 ]; do echo "строка $i истории - 中文 $i"; i=$((i+1)); done'` | the lines run by |
| Shift+Page Up until it stops | the top is `строка 0 истории - 中文 0`: all 12,000 kept (k270-budget-1 kept about the last 10,000: a row of these is 69 bytes now, 99 before) |
| Make the window narrower and wider | the lines wrap again, whole, the Cyrillic and Chinese as written |
| `echo 'emoji 😀 x'` a few times, then scroll back | the emoji and the x after it as written |
| The first start after this update, if a terminal ran before it | `[term] the kept text is in a layout this terminal does not know (0x5447000d, not 0x5447000e): starting with a blank screen`, once |
| `display crash terminal` | the terminal comes back with its whole history |
