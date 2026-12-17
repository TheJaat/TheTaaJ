# The terminal moves its drawn rows on a scroll (term-scroll-1)

*Journal entry #NNN · MaK-WSL/desktop, 2026-12-17. On `irq-time-1`. K212's printed-line part, after display-present-1. Output of differing lines made the terminal redraw every cell whose row's text changed, glyph by glyph, at each scroll. Now it moves the pixels up as the rows moved, and draws only the new rows. It does this only when that is the cheaper way.*

## Why

display-present-1 left a printed line costing term about 0.6 ms on one CPU, measured with 24 identical lines. With differing lines, the usual case (`ls`, logs, a build), the terminal does much more. CPU per process around `cat` of a 300-line file, one CPU, under KVM:

| | term | display |
|---|---|---|
| `cat v300` (300 differing lines) | 49-61 ms | 17-23 ms |
| `cat s300` (the same line 300 times) | 7-9 ms | 4-5 ms |

`sync` keeps a record of what each cell shows (`Shown`) and draws a cell only when the grid's cell differs. After a scroll, row r shows what row r+1 showed. With differing lines nearly every cell differs from the record, so a scroll redrew the whole pane glyph by glyph. With identical lines nothing differed, so nothing was drawn.

## The change

- **console** (`Grid`): `scrolls`, a wrapping count of lines the whole screen scrolled up (`scroll_up` with the region the whole screen, either screen). A scroll of part of the screen (DECSTBM) is not counted. `LAYOUT` becomes 9: a grid kept from an older terminal is not adopted, as at each layout change since term-7. The count needs no value of its own: two readings' difference is all that is used. Host test: whole-screen scrolls counted (newlines at the bottom, `CSI S`), a region's not.
- **gfx** (`Surface::move_up`): a rectangle's rows moved up within the surface (`copy_within` per row), cut to the surface. Host test.
- **term** (`sync`): `Shown` keeps the grid's `scrolls` as of its last drawing. When the count moved by n (at least 1, fewer than the rows) and the view is at the bottom (not up in the history, K270), the cell area's pixels move up n rows (`move_up`) and the record moves with them (`Shown::shift_up`). The bottom n rows are forgotten, and the cursor as drawn moves with its row. The cell-by-cell comparison then draws what still differs: the new rows, and anything else that changed. The damage is the whole cell area, since its pixels moved.

**Never wrong, only sometimes no help.** After the move, the record still says truly what each drawn row shows, whatever else happened to the grid in between: an erase, the alternate screen, the search's bar (whose rows are forgotten after each drawing anyway). So the comparison draws whatever differs, as before.

## A first version made identical lines slower

Moving at every scroll cost the identical-lines case: term 7-8 ms became 19-22 ms, the display 5 became 27-34 ms, and `cat s300` took 0.05-0.07 s instead of 0.02 s. With identical lines nothing had to be drawn, and the move added a pane's worth of pixels copied and a pane's worth of damage for the display to compose, at every batch.

**Fix:** move only when more rows match the record after the move than before. Before moving, `sync` counts rows whose characters and looks match the record in place, and rows that match it one scroll up. Marks are not compared: this only chooses the cheaper way, and either way is right. The comparison costs term about 1-2 ms per 300 lines (`cat s300`: 7-8 ms before, 9-10 ms now).

## The proof

Three interleaved pairs, one CPU, KVM, `ps` around each `cat`; irq-time-1 (before) against this branch:

| | before | after |
|---|---|---|
| `cat v300`: term | 49-56 ms | 20-21 ms |
| `cat v300`: display | 17-18 ms | 27-28 ms |
| `cat v300`: took | 0.10 s | 0.06-0.07 s |
| `cat s300`: term | 7-8 ms | 9-10 ms |
| `cat s300`: display | 4-5 ms | 6 ms |
| `cat s300`: took | 0.02 s | 0.02 s |

The display does more for differing text: each batch that moved damages the whole pane, and the terminal now finishes faster, so there are more batches. Term and display together still go from about 70 ms to about 48 ms, and the command from 0.10 s to 0.06-0.07 s.

**The same pixels.** The same keys (`cat v300`, `cat s300`, `cat v300`) on both kernels, and QEMU's screenshot at the end: 84 pixels of 786,432 differ, all in the clock at the top right (08:54 against 08:59, the boots minutes apart). The terminal's window is identical, pixel for pixel, after three cats' moves.

## Goals kept

| goal | how |
|---|---|
| the same screen | the record moves with the pixels, the comparison as before; the screenshot comparison |
| never slower where nothing moved | moved only when more rows match moved; identical lines 0.02 s as before |
| the kept text after a crash | `LAYOUT` 9: an older grid is refused and the terminal starts blank, as at every layout change |

## Testing note

- `cd gfx && cargo test`: 21 passed (1 new). `cd console && cargo test`: 52 passed (1 new), 1 ignored.
- gui64-test, aarch64-gui-test, screen64-test, aarch64-screen-test, edit64-test, aarch64-edit-test (scrolling regions, the alternate screen), languages64-test, aarch64-languages-test (rows beyond ASCII, drawn whole), boot64-test: all passed.
- The screenshot comparison above (QEMU's `screendump`, KVM, one CPU).
