# 24-bit colour, exact (term-7)

*MaK-WSL/desktop, 2026-12-10. Stacked on `stop-2` (on `term-6`, on `stop-1`). The last of K269's colours.*

## Why

Since term-1, `SGR 38;2;r;g;b` was kept to 4 bits a channel (4096 colours). A cell's look is one u32 (two 13-bit colours and four style bits), and there was no room for 48 bits of colour. Programs with true-colour themes (editors, `bat`, compilers' diagnostics with 24-bit palettes) showed banded, shifted colours.

## What it is

The coordinator suggested making a look a u64. I measured what that would cost first, and took a cheaper way with the same result on the screen.

- **A colour table in the grid** (`console`, `Grid::direct`): 4096 slots, each 0 (free) or `DIRECT_IN_USE | 0xRRGGBB`. A look's colour with the `DIRECT` bit names a slot instead of holding the colour. A look stays one u32, so the screen, the alternate screen and the history (two words a cell) keep their size.
- **`Grid::encode`** (SGR 38;2 and 48;2):
  - A colour that is exactly one of xterm's 16-255 (the cube and the greys) is stored as that index and takes no slot. The 16 named colours are left out, as a theme may change them one day.
  - Otherwise the colour is looked up from its hash, over at most `DIRECT_PROBES` (32) slots: the same colour reuses its slot, or a free slot is taken.
  - If none is free, `collect_colours` runs, at most once every 256 new slots (`direct_taken`), so that a program asking for colour after colour does not search the whole grid each time. If there is still no room, the colour becomes the nearest of 16-255 (`nearest`).
- **`collect_colours`**:
  - It frees every slot no look names. It looks at every row of the screen (those a smaller window hides too), the main screen's while the alternate one is shown, every history line, the pen, and the two saved cursors' pens.
  - If fewer than 1/8 of the slots would then be free (a long gradient scrolled into the history), the history gives its colours up. History looks that name a slot the screen does not use become the nearest of the 256 (`History::map_attrs`), and those slots are freed too.
  - So **what is on the screen is always exact**, and what scrolled away is kept close.
- **A redraw after slots are freed**: a freed slot may later name another colour, while a cell's look is the same number. So `Grid::colours_generation` changes on every collection and on `reset`. The terminal (`sync`) then forgets what it drew and draws everything again.
- **Reading a colour** needs the grid now: `Grid::foreground(attr)` and `Grid::background(attr)` replace `Attr::foreground()` and `Attr::background()`. term's `Colours::of` takes the grid (`None` for the tab bar and the search bar, which use only the terminal's own colours). lineedit's test helper is changed to match.
- **Any bits are still a value:** a slot word with any bits is a colour (a free one is the default), and a slot index is taken `% DIRECT_COLOURS`. A grid found in memory after a crash is read safely, as before.

### The kept memory's layout (the coordinator's condition 1)

- `Grid` now starts with a `layout` word: `console::LAYOUT`, `0x5447_0002` ("TG", layout 2), set by `reset`.
- `adopt` refuses a grid whose word is not LAYOUT. Before term-7, a grid began with its first cell's character, which is never that value.
- term logs `[term] the kept text is in a layout this terminal does not know (X, not Y): starting with a blank screen`. It also clears the panes' store magic: the store comes after the grid, and the grid's size has changed.
- The panes' store magic goes from `TPN1` to `TPN2`, for the same reason.

### Memory (the coordinator's condition 2)

Measured with `size_of::<Grid>()` on the host, before (stop-2's `console`) and after:

| | Before | After | Change |
|---|---|---|---|
| A grid (one pane, with its 1000 lines of history) | 1,470,688 bytes | 1,487,088 bytes | +16,400 (+1.1%) |
| What a terminal draws from (`Shown`) | | +4 bytes | |
| init's kept memory (2 MiB), left after the first grid | 626,432 bytes | 610,048 bytes | still more than the 196,864 the panes' store needs (checked at compile time) |

A u64 look would have added 307,200 bytes for the screen and the alternate screen, and half again for the history (three words a cell instead of two, about 393,216 bytes for the same 1000 lines). That is about +700 KB a pane, +47%. It would also have left too little of init's 2 MiB for the panes' store unless `KEPT_SIZE` (TheKernel's abi) grew.

## Bugs

None found in the code. Two tests changed with it:
- `colours` in the SGR test now expects the colours exactly (`255,128,0` and `1,2,3`, where it had `255,136,0` and `0,0,0`).
- The random-memory test in `no_bytes_make_it_panic` sets `layout` to LAYOUT before it calls `adopt`. Without that, random memory would be refused for its layout before the other checks were tested at all.

## How I checked it

- `console`'s host tests: 35 pass. Among them is the new `twenty_four_bit_colours_of_term_7`:
  - exact colours, foreground and background;
  - the same colour takes one slot;
  - a cube colour takes none;
  - 40,000 distinct colours over many screens: every cell on the screen is exact at the end, the oldest history line is close (one of 16-255), the newest is exact;
  - `reset` frees every slot, and another layout is not adopted;
  - the generation changes when slots are freed;
  - any bits in the slots are read without a panic.
- `gui`'s host tests: 152 pass. `lineedit`'s: 27 pass.
- `term` builds for x86_64 and AArch64.
- **Boot tests: for the night** (the user's rule):
  - `gui64-test` and `aarch64-gui-test`: the terminal's drawing, colours and kept-text checks after a restart (now in layout 2);
  - `edit-test`: the editor's colours.

## For the coordinator

- K269's colours are done. Of K269, only `TERM` for programs is left; it waits for programs to get an environment.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `console`'s host tests: 35 pass. Among them is the new `twenty_four_bit_colours_of_term_7`:
  - exact colours, foreground and background;
  - the same colour takes one slot;
  - a cube colour takes none;
  - 40,000 distinct colours over many screens: every cell on the screen is exact at the end, the oldest history line is close (one of 16-255), the newest is exact;
  - `reset` frees every slot, and another layout is not adopted;
  - the generation changes when slots are freed;
  - any bits in the slots are read without a panic.
- `gui`'s host tests: 152 pass. `lineedit`'s: 27 pass.
- `term` builds for x86_64 and AArch64.
- **Boot tests: for the night** (the user's rule):
  - `gui64-test` and `aarch64-gui-test`: the terminal's drawing, colours and kept-text checks after a restart (now in layout 2);
  - `edit-test`: the editor's colours.
