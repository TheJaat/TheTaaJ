# The terminal's panes: a split refused when it would not fit, and their colours kept through a crash (term-28)

*Journal entry #NNN · MaK-WSL/desktop, 2026-12-19. On `mak-1222` (45eba882d, `rows-true-mak-4`). K271 (tabs and split panes): what its row named as left.*

*Searched first (`git log -- user/src/bin/term.rs gui/src/terminal.rs`, the term-* journals): most of what the row named as left was already built and merged, and is not built again here.*
- *Panes above one another and nested splits: `term-4` (entry 525) - `gui::terminal::Node`, a tree of splits beside or below, each half split again; Ctrl+Shift+E a pane below; closing a pane gives its place to the other half (`Node::without`); `arrange` gives each pane its rectangle and the lines between.*
- *Sizes: `term-11` (entry 540) - each split's share, moved by Alt+Shift and an arrow or by dragging the line, each pane kept to `PANE_COLUMNS_MIN` x `PANE_ROWS_MIN` (8 x 2).*
- *Moving the keys by the keyboard: `term-9` (entry 534) - Ctrl+Shift and an arrow, `gui::terminal::neighbour`, host-tested and in gui-test.sh.*
- *The other panes through a crash: `term-4` - their text and the tabs' shapes in init's kept memory (`Kept`), a new shell for each. `term-15` (entry 550) - the layout kept in the settings for a start on purpose.*

*K271's row (rows-true-mak-4) said all of these were left. It is corrected here.*

## Why

Two gaps remained in what term-4 and term-11 built.

- **A split was never refused.** Ctrl+Shift+D or E in a small window, or in a pane already at its least, still made the new pane. `arrange` keeps every pane 8 columns and 2 rows only where the part is big enough. Where it was not, the panes were squeezed down to a cell. A shell in a pane one column wide is no use, and term-11's rule ("each pane keeps 8 columns and 2 rows") held for a moved line but not for a split.
- **A crash lost the other panes' colours.** term-4 kept their text alone, as UTF-8 lines. After a crash the first pane came back as it was (its grid is the kept memory itself), and the others came back plain. A wide character's second cell was also written as a space after it, so each wide character moved every character after it on its line one column right. A wrapped line came back as separate lines.

## What changed

- **`gui::terminal::split_fits(place, tabs, tab, pane, below)`** (`gui/src/terminal.rs`) is pure and host-tested. It says whether `pane` may be split that way.
  - The tab is split on a copy, and its least size (`Node::least`: widths added beside, heights below) is compared with the tab's part of the window (`tab_area`, which `arrange` now shares; the tabs' bar takes its row).
  - `arrange` keeps every pane at its least exactly when the part is at least the tree's least. So this check refuses precisely the splits that would squeeze a pane, and the test checks both directions of that claim.
  - False for a pane not in the tab.
- **term** (`user/src/bin/term.rs`): Ctrl+Shift+D and Ctrl+Shift+E check `split_fits` before a shell is asked for. Refused, the log says `[term] window W: no room to split pane P beside|below: each pane keeps 8 columns and 2 rows`, the same words as term-11's line at its end. Ctrl+Shift+T is not checked: a new tab has the whole part.
- **`console::Grid::kept_text(out)`** (`console/src/lib.rs`) is pure and host-tested. It writes a grid's lines (history and screen, the newest that fit, the empty ones at the bottom left out) as bytes that, written to a grid of the same size, show them again:
  - each line as UTF-8 with its marks, a wide character's second cell left out;
  - its looks as SGR (`kept_look`: `ESC [ 0` with `;1 ;3 ;4 ;7`, `38;5;N` or `38;2;R;G;B`, `48;...`), each line starting and ending with the plain look, so the oldest line kept needs nothing before it;
  - a line that ends: its plain blanks dropped (a blank with a background colour is kept), then `\r\n`;
  - a wrapped line (term-19's marks): written its whole width, with nothing after it, so it wraps again where it did.
  - It takes no memory; the kernel uses this crate too.
- **term's `Kept::save`** uses `kept_text` in place of its own `text_of`, now removed. The restore is unchanged: it already wrote the kept bytes into the new pane's grid through the grid's parser. So the kept memory's format is still `TPN2`: a slot written before term-28 (text alone) reads as it did.
- **`docs/terminal.md`:** the refusal in the tabs-and-panes table, and the crash paragraph's "without colours" replaced.

| Decision | Chosen | Rejected, and why |
|---|---|---|
| When a split is refused | On the key, before a shell is asked for | After the shell came: a shell started and then closed for nothing |
| What "fits" means | The whole tab's least, so every pane keeps 8x2 | Only the two new halves: a nested split also moves the lines above it (`least` adds up), and could squeeze a neighbour |
| A window made smaller later | Still squeezes the panes, as before | Refusing a resize: not the terminal's to refuse |
| How the colours are kept | SGR in the kept text, read back by the grid's own parser | The grids' cells and looks as they are: 1.4 MiB a pane against 200 KiB of room (term-4's reasons); a format of our own: a second reader to keep in step |
| Links (OSC 8) through a crash | Their look (colour, underline), not the address | The addresses: up to 64 x 512 bytes a pane, and a link acted on after a crash should come from the program again |

## Bugs

- **A wide character's second cell kept as a space** (term-4's `text_of`). Evidence: `line_at` reads a wide character's second cell as `' '`, and `text_of` wrote every cell's character. So `中z` was kept as `中 z`: written back, `z` landed a column to the right, and so did the rest of the line. Fix: `kept_text` leaves out the second cell (`Cell::WideTail`). Proof: `a_grid_kept_as_text_shows_the_same_cells_and_looks_again` compares every cell after a round trip, and the kept bytes hold `中z`. The mutation that writes a space there fails it.
- **A split could squeeze panes below their least.** Evidence: `arrange` gives a part smaller than its tree's least the share it asks for, unclamped (`split_at` with `least > most`). Five panes beside in 352 pixels, where four fit at 88 each, gave each about 70. Fix: `split_fits`, checked on the key. Proof: `a_split_that_would_leave_a_pane_too_small_is_refused`.

## Tests

- **gui:** 277 pass (276 before) + 4 + 8 + 5 + 1 + 3 + 4 (toolkit_api's included). The new `a_split_that_would_leave_a_pane_too_small_is_refused` covers:
  - four beside fit 352 pixels, a fifth does not;
  - below needs 96;
  - three beside in 351 do not take a fourth;
  - a pane not in the tab;
  - the tabs' bar's row counted;
  - a nested tree: splitting 0 below needs no width, splitting 2 beside needs 264, and the line above moves to keep the left pane;
  - over 18 x 17 window sizes, 1 and 2 tabs, and trees grown by 7 splits each way: every split taken leaves every pane at least 8x2, and every split refused would not have.
  - Mutations: the tabs' bar ignored, and the height not compared. Each fails it.
- **console:** 65 pass, 1 ignored (64 before). The new `a_grid_kept_as_text_shows_the_same_cells_and_looks_again` writes into a 12x4 grid:
  - plain text; red; bold, italic, underline and inverse; 256-colour text on a 24-bit background, then 24-bit text;
  - a wide character and a combining mark;
  - a background erased to the line's end;
  - a line that wraps twice;
  - enough lines to fill the history.
  - It keeps them, writes them into a second grid, and compares every line's cells, colours, styles and wrap. In 80 bytes, the newest lines alone come back, the same as the first grid's last lines. An empty grid keeps nothing.
  - Mutations, each failing it: a wide character's second cell as a space; wrapped lines trimmed and ended; no SGR.
- **term:** `cargo clippy --release --bin term` (x86_64) shows no warning on the changed lines; `cargo check --release --target aarch64-unknown-none --bin term` passes.
- No boots: this task was host tests and builds only.

## What is still missing

- **The other panes' shells and programs through a crash** (term-4's "Not done", unchanged). Each comes back with a new shell; keeping the old ones would need init to hold every pane's channel pair, as it holds the first's.
- **Links' addresses** through a crash (see the table): the look is kept.
- **The history kept for the other panes** is what fits in their slot of init's kept memory (about 200 KiB each, now including the SGR). A long, colourful history keeps fewer lines than plain text did.
- **The first pane's grid is still the only one kept whole**: cursor position, modes, the alternate screen's separate main screen and the tab stops of the others are not kept. A restored pane starts with its text, then a line, then its new shell's prompt.
- **A split asked for while another is still coming** is checked against the tab as it is, without the one coming. When both land, the second may squeeze. Two splits within the time a shell takes to start are rare. Counting `wanted` would mean placing a pane that does not exist yet.
- **A split refused says so only in the log.** The terminal has no status line or bell of its own to show it in the window.
- Boots: none was run for this branch. boot64-test's crash of the terminal (`TERMINAL_KEYS`, a tab open) runs the new `kept_text` path, and its `pane 1 put back` check still applies. The colours can be seen only in a screendump, which it does not take. See the testing note.

## The goals

The panes keep their least size, which was a promise only half kept (a moved line kept it, a split did not). A crash of `term` loses less: every pane comes back as it looked, not only the first. Both changes are pure functions tested on the host, in the crates that hold the logic (`gui::terminal`, `console`), so `term` itself only calls them.

## Testing note

Not booted yet. Host: `cd gui && cargo test` (277 + 25), `cd console && cargo test` (65, 1 ignored), term clippy x86_64 and check AArch64. Proposed for `kernel/kernel64/scripts/gui-test.sh` (TheKernel's script; not edited here, proposal only), after term-9's `ctrl-shift-left` steps while tab 2 has panes 1 and 2 side by side: `ctrl-shift-e` repeated until `see:no,room,to,split,pane,1,below`. The window's height decides when (`PANES_MAX` = 4 may come first in a big window, so the check must accept either `no room to split` or `no room for another pane`). By hand in a terminal at its normal size:
- Ctrl+Shift+D three times. The fourth pane comes only if each keeps 8 columns. Make the window narrow and try again: the log says `no room to split pane P beside`.
- In a second pane, `printf '\033[1;31mred\033[0m \033[44mblue\033[K\033[0m\n'`, `echo 中z`, and a line longer than the pane. Then crash the terminal, as boot64-test's `TERMINAL_KEYS` do. After `pane 1 put back, its text kept (N bytes)` in the log, the restored pane shows red bold, the blue to the line's end, `中z` with no space, and the long line wrapped as before.
