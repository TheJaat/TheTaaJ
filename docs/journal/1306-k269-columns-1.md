# k269-columns-1 (M8, K269): columns scrolled sideways (DECBI, DECFI, DECIC, DECDC)

*Journal entry · MaK-WSL, 2026-12-24. On m8-1 (6b3970017). TheTaaJ: console (`column_index`, `scroll_sideways`, `wrap_column`, `last_column`, the parser's `' }` and `' ~`, `insert_blanks` and `delete_cells` given the row, two tests), docs/terminal.md, K269's row. No kernel change. K269's row left DECBI/DECFI and DECIC/DECDC after k269-margins-1 and k269-decrqm-1.*

## Why

The VT420 and xterm can scroll the columns between the left and right margins sideways, as IND and RI scroll rows:
- **DECBI** (`ESC 6`, back index): a column left; at the left margin the columns move right instead, a blank column coming in.
- **DECFI** (`ESC 9`, forward index): a column right; at the right margin the columns move left.
- **DECIC** (`CSI Pn ' }`) and **DECDC** (`CSI Pn ' ~`): Pn columns in or out at the cursor's, in every row of the scrolling region.

vttest's VT420 screens use them; a program that pans a wide table sideways inside margins can too. Before this branch `ESC 6` and `ESC 9` did nothing, and `CSI ' }` and `CSI ' ~` were swallowed.

## What changed

Written after xterm's own code (`xtermColIndex` and `xtermColScroll`) and ctlseqs:
- **`scroll_sideways(column, at, n, insert)`** is xterm's `xtermColScroll`. All four codes use it.
  - It works only while the cursor's row is inside the scrolling region and its column is inside the margins. Otherwise it does nothing, as xterm ignores the code.
  - Each row of the region is then changed as ICH or DCH would change it at column `at`, up to the right margin (`insert_blanks` and `delete_cells`, which now take the row). Wide characters and marks are kept or cut the way ICH and DCH already do it (k269-margins-1's Bugs 1 and 2). Erased cells take the pen's background (bce).
  - The cursor does not move.
  - The rows lose their wrap mark (`wrapped`), as `scroll_columns` does. Their text has moved apart, so `reflow` must not join a row to the next one as one line.
- **DECIC and DECDC:** `n` columns at the cursor's column. 0 or none is 1. Only the first number counts. The count is capped at the screen's width (`MAX_COLUMNS`), and each row caps it again at what is left up to the margin, so a count of 4294967295 costs no more than a whole row. The sequence needs `'` as its only intermediate and no marker. `CSI ? ' }`, `CSI " }`, `CSI ' |` and `CSI $ ~` do nothing.
- **DECBI and DECFI** (`column_index`), as `xtermColIndex`:
  - DECBI with the cursor exactly on the left margin inserts a blank column there. DECFI with the cursor exactly on the right margin deletes the left margin's column, so a blank one comes in at the right margin.
  - Anywhere else the cursor moves a column, up to the screen's edge. xterm compares the column with the margin exactly, so a cursor outside the margins moves into them or to the edge and never scrolls them.
  - With no margins set, the margins are the screen's edges, so DECBI at column 1 and DECFI at the last column scroll the whole width.
- **A wrap that is due:**
  - xterm keeps the cursor on the last column with a flag. This grid puts it one past the column (at the screen's edge, or past the right margin with MARGIN_WRAP).
  - `wrap_column` puts it back on the last column (`last_column`, the same rule as `csi`'s moves) and ends the wrap. DECBI and DECFI always end it.
  - DECIC and DECDC end it only when they act. Ignored, they change nothing, as in xterm.
- **DECRQM:** no mode goes with these codes, so `mode_state` is unchanged. There is no terminfo entry in the repo (NNN-k269-decrqm-1): xterm-256color has no capability for them, and none was added.
- docs/terminal.md: rows for `ESC 6`/`ESC 9` and `CSI n ' }`/`CSI n ' ~`. K269's row: what was left is built.

## Bugs

None in the code. Two of my own test lines were wrong at first, and the code was right both times:
- I set a one-row scrolling region (`CSI 2;2 r`). DECSTBM refuses that, so the region stayed the whole screen.
- I expected a CAN in the middle of `CSI ' }` to leave the row as it was. The cancel ends the sequence, so the `}` after it is text, as for every other sequence.

One redundant check was found by mutation and taken out (Tests, below).

## Tests

- `cd console && cargo test --release`: 85 pass, 1 ignored (83 before). New:
  - `columns_go_in_and_out_decic_decdc`:
    - DECIC and DECDC with no margins; 0 and none counted as 1; counts of 2, 99999 and 4294967295; the last column;
    - between margins 2..4, at the cursor's column and at each margin;
    - from left of the margins, right of them and at the screen's edge: nothing, and the cursor kept;
    - the region's rows only, and nothing from a row outside it;
    - a wrap due at the edge and at the right margin, which acts and ends;
    - a wrap due with the code ignored, which stays due;
    - a wide character moved whole, one pushed off blanked, one cut at its tail;
    - a mark kept with its character; the wrap mark cleared;
    - the damage reported, and none when ignored;
    - five near misses and a cancelled sequence; the sequence written a byte at a time.
  - `back_and_forward_index_decbi_decfi`:
    - moves inside the screen;
    - scrolls at the screen's edges with no margins;
    - a wrap due at the edge, for DECFI and DECBI, and at the right margin;
    - the scrolls at margins 2..4, and moves inside them;
    - moves from outside the margins (at the screen's edge, nothing), never a scroll;
    - the region's rows only, and nothing at the margin from a row outside the region;
    - the damage reported (a scroll, not a move);
    - bce.
  - The 83 tests from before pass unchanged.
- **Hand mutants**, each a full `cargo test --release` under the cap (CPUQuota=300%, MemoryMax=4G): 20 tried, 19 caught at the first run. They covered:
  - DECBI's and DECFI's scrolls, DECFI's column (`left`, not the cursor's), DECBI inserting rather than deleting;
  - both moves' bounds;
  - the region check and the margins check, the bound at the right margin for both directions, the region's last row;
  - the wrap mark; DECIC and DECDC swapped;
  - the wrap ended after acting and kept when ignored; MARGIN_WRAP's column; DECBI/DECFI's normalized column;
  - Pn 0 read as 0; a private marker accepted; the damage.
- **The one survivor** removed the margins check on the cursor's column. A third check, that `at` lies inside the margins, did the same work: `at` is the cursor's column for DECIC/DECDC and the left margin for DECBI/DECFI. That check was taken out, with a comment saying why, so the code reads as xterm's (the cursor inside the margins). Rerun: the same mutant is caught. 20 of 20.
- `cd console && cargo clippy --release --all-targets`: no warnings.
- user/, x86_64: `RUSTC_BOOTSTRAP=1 cargo clippy --release --bin term` gives no warning in console. (Without RUSTC_BOOTSTRAP, cargo stops at "-Zjson-target-spec", as user/.cargo/config.toml says.)
- user/, AArch64: `cargo check --release --target aarch64-unknown-none --bin term` passes.
- All of these ran capped (`systemd-run --user --scope -p CPUQuota=300% -p MemoryMax=4G nice -n 15`, `-j 3`).
- **Not booted.** No fuzz run.

## What is still missing

- A TheTaaJ terminfo entry (`smglr`, and so on) is still the user's decision (NNN-k269-decrqm-1).
- DECSERA, DECFRA, DECCRA and the other VT420 rectangle operations are not part of K269's row and are not done.

## The goals

The terminal stays a program in user space. Every column scroll is bounded by the margins and the screen, whatever count is sent. A grid kept through a crash with odd margins gets the edges from `margins()`, as before.

## Testing note

Not booted. Boot steps for MaK-WSL: `make run64` (or `make gui64`), open a terminal, and type each line followed by Enter. `printf` takes `\033` as ESC.

| Type | You should see |
|---|---|
| `printf '\033[2J\033[H1234567890\n1234567890\033[1;3H\033[2\047}\033[3;1H'` | `12  34567890` on rows 1 and 2: two blank columns in at column 3, the rest moved right (`\047` is `'`) |
| `printf '\033[2J\033[Habcdef\nabcdef\033[1;1H\0336\0336\033[3;1H'` | `  abcdef` on both rows: DECBI twice at column 1, the cursor staying there |
| `printf '\033[2J\033[H1234567890\n1234567890\033[?69h\033[3;6s\033[1;6H\0339\033[?69l\033[3;1H'` | `12456 7890` on rows 1 and 2: margins at columns 3 to 6, DECFI on the right margin, so column 3 between them went out and a blank came in at column 6; the columns outside the margins did not move |

Automated: `cd console && cargo test --release`. `make test64` sends none of these codes.
