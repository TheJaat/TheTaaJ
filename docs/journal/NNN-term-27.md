# The cursor's shape and origin mode (term-27)

*Journal entry #NNN · MaK-WSL/desktop, 2026-12-18. On `term-26` (fcedd9430). K269 (the terminal's control codes): two of the sequences term-26's journal still left out.*

## Why

Two of xterm's sequences that programs send did nothing on TheTaaJ:
- `CSI Ps SP q` (DECSCUSR), the cursor's shape. vim and neovim send it to show a bar in insert mode and a block in normal mode; fish, zsh's vi mode and tmux do the same. term-26 checked only that it changed nothing on the screen.
- `CSI ? 6 h` / `l` (DECOM), origin mode. With it the rows that CUP, HVP and VPA name count from the scrolling region's top, and the cursor stays inside the region. A program that draws a status area with a region uses it, and vttest tests it. Without it the program's text went to the screen's top rows, over what was there.

## What changed

- **The cursor's shape** (`console/src/lib.rs`):
  - `CSI Ps SP q` stores Ps (0-6) in three bits of the grid's modes. A larger number is ignored and the shape stays as it was, as in xterm. Only the first number counts.
  - `Grid::cursor_style` returns a `CursorShape` (Default, Block, Underline, Bar) and whether it blinks: odd numbers blink, even ones are steady.
  - **0 is the terminal's own cursor**, the line under the glyph that term drew before. xterm's 0 means "the default", and the default is the terminal's to choose (kitty, foot and Alacritty treat it the same way). So a program that never sends DECSCUSR, or that ends by sending `CSI 0 SP q`, sees the cursor as it was. (The task's brief said 0 and 1 are a blinking block "as today", but today's cursor is a line, not a block. 1 and 2 are the block.)
  - The soft reset (`CSI ! p`) and the full reset (`ESC c`) give the terminal's own cursor again.
- **Drawing it** (`user/src/bin/term.rs`, `gui/src/terminal.rs`):
  - **Block:** the cell inverted. A plain cell is drawn with its ink and paper swapped. In a row drawn whole (text beyond ASCII), the cluster is shaped first and its pixels are then inverted (paper becomes ink, everything else becomes paper), over both cells of a wide character.
  - **Underline:** the cell's bottom rows. **Bar:** its left columns. Each is two font pixels thick: 2 screen pixels at scale 1, 4 at scale 2. Never wider or taller than the cell (`gui::terminal::cursor_line`).
  - **Blinking shapes are drawn steady.** The terminal has no timer to blink with. The grid keeps which was asked for, so blinking can be added later without a change to the grid.
  - When the shape changes, `sync` forgets the cursor's cell as drawn so that it is drawn again. A row beyond ASCII has the shape in its fingerprint.
- **Origin mode** (`console/src/lib.rs`), as xterm and the VT100 do it:
  - `CSI ? 6 h` sets it and `CSI ? 6 l` resets it. Either one homes the cursor: to the region's top-left when set, to the screen's when reset.
  - CUP (`H`), HVP (`f`) and VPA (`d`) count rows from the region's top and are clamped to its bottom (`row_named`). Columns are not affected: there are no left and right margins.
  - A new region (DECSTBM) homes the cursor to the region's top when origin mode is on.
  - The cursor's place report (`CSI 6 n`) counts the row from the region's top, as xterm does, so the number a program reads back is the one CUP takes.
  - DECSC (`ESC 7`, `CSI s`, mode 1048) saves origin mode with the place and the pen, and DECRC puts it back. As in xterm, the place is restored as saved and not moved into the region.
  - The soft reset turns origin mode off, and its saved cursor (home) has it off. The full reset turns it off too.
- **No new layout.** The shape, origin mode and the saved origin mode are bits of the modes word, which every layout has (INSERT, term-25, did the same). LAYOUT stays 10, so installing this does not give a restarted terminal an empty screen. A grid kept by an older terminal has the bits at 0: the terminal's own cursor, origin mode off. An older terminal adopting a newer grid drops them (the MODES mask). `cursor_style` gives a shape for any value of the three bits, including 7, which DECSCUSR never stores but memory found after a crash may hold.

## Bugs

None found. The two sequences were missing, not wrong; term-26's journal named the cursor's shape as not done.

## Tests

- **console:** 62 pass, 1 ignored (59 before). Three tests are new and one is changed:
  - `the_cursors_shape_is_kept_and_reset`: every Ps from 0 to 6; no number given; 7 and 99 ignored; another final byte, a private marker or another intermediate is not DECSCUSR; DECSTR; RIS; kept by `adopt`; any value of the bits is a shape.
  - `origin_mode_counts_rows_from_the_region`: vttest's origin-mode screen (region 23-24, DECOM, CUP 1;1 lands on row 23; off, CUP 1;1 lands on row 1); CUP, VPA and HVP clamped to the region; home; CPR relative and then absolute; set and reset home the cursor; DECSTBM in origin mode; a line feed at the region's bottom scrolls only the region; DECSTR; RIS.
  - `the_saved_cursor_keeps_origin_mode`: DECSC/DECRC and CSI s/u carry origin mode; the soft reset's saved cursor has it off.
  - `the_soft_reset_sets_modes_back_and_keeps_the_rest` (term-26's): its last check still holds (DECSCUSR writes nothing and does not move the cursor); its comment is updated.
- **Mutations:** four, each failing a test: `row_named` ignoring origin mode (2 tests fail), DECSC not saving origin mode, DECSCUSR not stored, CPR not relative.
- **gui:** 252 + 8 + 1 + 3 + 4 pass. `the_cursors_lines_are_two_font_pixels_at_the_cells_edge` is new: the underline and the bar at scales 0, 1 and 2, and a 1-pixel cell.
- **term:** `cargo check --release` for x86_64 and `aarch64-unknown-none`. clippy shows no warning on the changed lines (the warnings it shows were there before).
- **The kernel:** `cargo check --release` of kernel64 for x86_64 passes (it uses this crate for its font, `lastwords.rs`; the AArch64 kernel does not use it, and its check passes too).

## What is still missing

- Blinking: the shape is drawn steady (no timer in the terminal).
- DECRQSS for the cursor's shape (`DCS $ q SP q ST`, a program asking which shape is set) is not answered.
- The alternate screen (1049) saves the main screen's cursor without its origin mode. xterm's 1049 saves it as DECSC does. A program seldom leaves origin mode on across the switch.
- Left and right margins (DECSLRM), and with them origin mode's columns, are not done.

## The goals

The terminal does what programs written for xterm ask: vim's insert-mode bar shows where text goes, and a program that draws inside a scrolling region with origin mode puts its text where it means to. A program that ends with the soft reset leaves the shell's cursor as it found it.

## Testing note

Not booted yet. The boots: gui64-test and aarch64-gui-test (no check depends on the cursor's look; their terminal and search lines are unchanged). Only the terminal (`term`) reads programs' output through this grid; the kernel uses the crate for its font only. By hand in the terminal:
- `printf '\033[6 q'`: a bar at the left of the cursor's cell; `printf '\033[4 q'`: a line along the cell's bottom; `printf '\033[2 q'`: the cell inverted; `printf '\033[0 q'`: the line under the glyph again;
- `printf '\033[2J\033[20;24r\033[?6h\033[1;1HX\033[?6l\033[r\n'` puts X on row 20 and then gives the whole screen back.
