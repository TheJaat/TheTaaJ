# k269-margins-1 (M8, K269): left and right margins (DECLRMM, DECSLRM)

*Journal entry · TheJat-WSL, 2026-12-24. On k268-paths-1 (a0a365ab5), with TheTaaJ's main (0b4431645, M5 and M6 merged) merged in, so the M8 stack now sits on it. TheTaaJ: console (the margins, `Grid::margins`, `split_wide`, `scroll_columns`, LAYOUT 12, tests), docs/terminal.md, K269's row. No kernel change: TheKernel's main (8fb4aad), as main has it. This is K269's last leftover in build/m8-audit.md: "DECSLRM (left/right margins) and origin mode's columns".*

## Why

xterm, VT420 and later terminals can set left and right margins as well as top and bottom ones. tmux uses them to scroll one pane of a split window without redrawing the others: when the terminal's terminfo or a DECRQM says it can (`smglr`, mode 69). vttest has a screen of them. Before this branch `CSI ? 69 h` did nothing and `CSI l ; r s` saved the cursor. A program that set margins then drew over the whole width.

## What changed

- **DECLRMM (`CSI ? 69 h`, `l`):** a mode bit, MARGINS. While it is on, `CSI l ; r s` is DECSLRM. Off, `CSI s` saves the cursor as before (SCOSC), and the margins go back to the screen's edges, as xterm does.
- **DECSLRM (`CSI l ; r s`):** the margins, at least two columns (otherwise ignored), and the cursor home. `CSI s` alone is the whole width.
- **Between the margins**, as xterm does:
  - text wraps at the right margin to the left margin of the next row;
  - CR (and `\n`, NEL, CNL, CPL) go to the left margin;
  - a line feed at the region's bottom, RI at its top, SU and SD scroll only the columns between the margins. No line leaves the screen whole, so nothing goes into the history. From outside the margins, a line feed at the bottom does not scroll;
  - IL and DL work only from inside the margins, only on their columns, and put the cursor at the left margin;
  - ICH, DCH and insert mode move cells up to the right margin only;
  - CUF, CUB, BS, HT and CBT stop at the margins from inside them.
- **Origin mode counts columns** from the left margin (CUP, HVP, CHA, HPA, the home after DECSTBM, DECSLRM and DECOM). The cursor's place is reported that way too (`CSI 6 n`).
- **A wrap due at the right margin** is a mode bit (MARGIN_WRAP), because the column one past the right margin is a real place outside the margins. Any control code or sequence that may move the cursor ends it. SGR does not, and neither does REP or a bell, as in xterm. While it is due, `cursor()` shows the cursor on the margin's column.
- **A row wrapped at a margin** narrower than the screen is not marked as going on (`wrapped`). A scroll between the margins clears the mark of the rows it moves. Otherwise `reflow` would join a column of text into a line when the width changes.
- **A wide character cut by a margin** is blanked, both halves, when the rows scroll between the margins or cells move up to one (`split_wide`).
- **The margins go back to the edges** at a soft reset (DECLRMM itself stays on), a full reset, a resize, and when DECLRMM is turned off. A grid adopted from init's memory with margins that make no sense (left not below right, right past the screen, DECLRMM off) has the edges as its margins (`margins()` checks each time).
- **DECRQSS `s`** reports the margins, `ESC P 1 $ r L;R s ESC \`, or the edges while DECLRMM is off.
- **LAYOUT 12:** the two new words come after the scrolling region's. A terminal started after the update finds its old grid unlike its own and starts empty, once (as with k270-scrollback-1's 11).
- docs/terminal.md: the new rows, and the rows that changed. K269's row says what is built and what is left.

## Bugs

1. **ICH lost the marks of the character at the cursor, and split a wide character starting there.** Found in review, while reading `insert_blanks` to bound it at the right margin. Evidence: `insert_blanks` began with `self.clear(column, row)`. `clear` is for a cell about to be written over: it frees the cell's mark entry and blanks the tail of a wide character starting at it. ICH does not write over the cell at the cursor. It moves that cell right and keeps it, so an "é" made of e and U+0301 came out as a plain "e" (its entry free, and later reused by another mark), and a 中 at the cursor lost its tail. Cause: delete's prologue copied into insert, where the cell is kept, not dropped. Fix: `split_wide(row, column)` only cuts a wide character whose tail is at the cursor, which is the one case where a cell really is cut. Proof: `wide_characters_and_marks_at_the_margins` checks that "é" keeps its mark after ICH and that 中 moves whole. The mutant that puts the old `clear` back fails the test.
2. **ICH pushed half a wide character off the edge.** Found with Bug 1. Evidence: with 中 in a row's last two columns, ICH moved its head to the last column and dropped its tail, leaving a head with no tail. Fix: `split_wide(row, columns - n)` blanks a wide character that the shift would cut, at the screen's edge or at the right margin. Proof: "ab中", ICH at column 1, gives " ab " (the test above). The "ich no end split" mutant fails it.
3. **Five tests passed whatever the margins did.** Found by mutation: the first run had 5 survivors out of 37. (a) `margins()`'s checks (DECLRMM on, left < right, right < columns) were only tested with values far out of range. (b) DECSLRM's home was tested with the cursor already at home. (c) IL from outside and DL from outside were typed together, and the mutant's IL then DL put the text back. Fix: margins of exactly 3..3, 2..12 and sound margins with DECLRMM off; the cursor moved before DECSLRM, in origin mode too; IL and DL checked one at a time; a resize of the rows alone (the second way `resize` returns). Proof: the rerun below, every mutant caught.

## Tests

- `cd console && cargo test --release`: 82 pass (1 ignored, as before). New:
  - `the_left_and_right_margins_bound_text_and_its_wraps`: wrap to the left margin, no wrap mark, SGR keeping the wrap, CR, BS, the cursor shown on the margin, text right of the margins, refused margins, `CSI s` alone, the home.
  - `without_declrmm_csi_s_saves_the_cursor`: SCOSC as before; margins reset by `?69 l`, DECSTR, RIS and both kinds of resize; nonsense margins from memory.
  - `the_margins_scroll_only_what_is_between_them`: LF, RI, SU and SD; no history; no scroll from outside; with a region.
  - `lines_and_characters_go_in_and_out_between_the_margins`: IL, DL, ICH, DCH, insert mode and DECAWM off.
  - `origin_mode_counts_columns_from_the_left_margin`: CUP, CHA and the report; CUF, CUB, HT and CBT at the margins.
  - `decrqss_reports_the_margins`.
  - `wide_characters_and_marks_at_the_margins`: a wide character wrapped, and one cut by a scroll; Bugs 1 and 2.
  - The 75 tests from before pass unchanged, so text with no margins set behaves as it did.
- Mutants, by hand, each under the memory cap with a 120 s timeout: 38 tried, 38 caught (5 of them after Bugs 3). They cover each check in `margins()`; DECSLRM's home, one-column refusal and DECLRMM gate; DECLRMM's, DECSTR's, RIS's and both resizes' resets; the wrap's target, mark, flag, SGR exception and pending edge; CR; BS; CUF; CUB; CBT; HT; origin mode's columns and their clamp; the report's column; LF from outside; both scrolls' column path; the split at the right margin; IL/DL from outside and their column; ICH and DCH bounds; Bugs 1 and 2; insert mode's bound; the cursor shown; and DECRQSS `s`.
- `FUZZ_JOBS=1 nice tools/fuzz.sh run 300 terminal` (any bytes written to a grid of any size, resizes, adoption of a grid whose words were changed at random), on the stack's corpus: coverage 7395 (6886 before this branch), 1469 inputs kept, no crash.
- `cd console && cargo clippy --release --all-targets`: no warnings. user/: `cargo clippy --release --bin term`: none in console. `cargo check --release --target aarch64-unknown-none --bin term`: passes.
- **Not booted.**

## What is still missing

- DECBI, DECFI, DECIC and DECDC (scrolling columns sideways). vttest uses them; programs seldom do.
- DECRQM (`CSI ? 69 $ p`): no mode is reported yet, so tmux learns of the margins only from terminfo. xterm-256color's entry does not list `smglr`, so tmux will not use them until TheTaaJ's TERM entry says so (a separate change).
- A selection or a search's highlight does not know the margins. It is drawn over the screen's cells as before, which is right, because the cells are where they are.

## The goals

The terminal stays a program in user space, and the grid is still made of numbers it holds. Every margin read from memory is checked before use, so a grid kept through a crash cannot make the terminal write outside a row.

## Testing note

Not booted. Boot steps for MaK-WSL:

1. `make run64` (or `make gui64`) and open a terminal.
2. Type each line and Enter. `printf` takes `\033` as ESC.

| Type | You should see |
|---|---|
| `printf '\033[2J\033[H\033[?69h\033[10;20s\033[30;10H'; for i in 1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 37 38 39 40; do echo line $i; done; printf '\033[s\033[?69l'` (one line) | on a screen of fewer than 40 rows: `line N` in a narrow column from column 10. Once it reaches the bottom only that column scrolls, and the command's own text left of column 10 on the rows above stays where it was. Then the margins are gone and the prompt is full width |
| `printf '\033[2J\033[H\033[?69h\033[5;8s\033[1;5Habcdefghij\033[?69l\033[5;1H'` | `abcd` on row 1, `efgh` on row 2 and `ij` on row 3, each from column 5 |
| `printf 'xyz\033[s\033[1;1H\033[uQ\n'` | `xyzQ`: with DECLRMM off, `CSI s` still saves the cursor (SCOSC) |

DECRQSS `s` is host-tested only: its answer would come back as typed keys.

Automated: `make test64` runs no margins (nothing in it sends `?69 h`), so it checks that nothing else changed. The terminal's journal-kept grid starts empty once after the update (LAYOUT 12).
