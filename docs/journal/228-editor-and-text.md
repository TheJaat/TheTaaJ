# The editor grows up, and text beyond ASCII

*Journal entry #228 · a step, MaK-WSL/desktop's group B of 2026-11-29: J49 (the editor: undo, selection, copy and paste, search, go to line, line wrap), K43 (characters beyond ASCII drawn, not '?') and K117's first part (a TrueType rasteriser of our own, fonts tried in turn), written on MaK-WSL.*

## Why

`edit` could type, save and page - and nothing else: no undo, no selecting, no finding. And everything beyond ASCII was a '?': a name with an accent, a Greek letter in a formula, a box-drawing line in a program's output. TheTaaJ's font is 5x8 pixels of ASCII.

## How it works

**The editor (J49, `gui::text`, tested on the host).** Every change to the text goes through two primitives - put text in at a place, take out from one place to another - and each is kept as a `Change` (what, where, the cursor before and after) to be undone: Ctrl+Z takes back, Ctrl+Y does again. Letters typed one after another join one change, so Ctrl+Z takes back a word, not a letter; a space, a move or a save ends it. A selection typed over is two changes undone as one. The text as saved is remembered by where the list of changes stood, so undoing back to it clears "[modified]".
- *Selecting*: Shift with any move (the window is told the modifiers with each key, `Event::KeyCode`, before the key's bytes), a drag with the pointer, Shift and a click, Ctrl+A. Typing, Backspace, Delete, Enter and a paste replace it; Escape (its key code: its byte alone starts the arrows' sequences) drops it. It is drawn amber, as the title of the window with the keys.
- *Copy, cut, paste*: Ctrl+Shift+C and V as before (K120), and Ctrl+Shift+X - the display's, as the others, never the window's: `Event::Cut`, which the program answers as Copy and then takes the text out. A copy nobody asked for is still refused, so a program cannot fill the clipboard by itself. A paste is put in at once, one change.
- *Find* (Ctrl+F) and *go to line* (Ctrl+L) ask in the status line; the keys answer until Enter (Ctrl+J) - Escape or Ctrl+G drop the question. A find selects the next match after the cursor, round to the start; Ctrl+N finds the next.
- *Wrap* (Ctrl+W): long lines go on onto the rows below instead of the view scrolling sideways. The view is then counted in rows, not lines: Up and Down go a row on the screen, keeping the column; a click finds the row's line and part.
- `edit` logs what each key did (`undone`, `found`, `went to a line`, what is selected): the test reads it.

**TrueType (K117, the new crate `ttf`, tested on the host).** Our own: the font's tables read where they lie (`head`, `maxp`, `cmap` formats 4 and 12, `loca`, `glyf`, `hhea`, `hmtx`), every read checked - a broken font is a glyph that is not there, never a panic (a test flips bytes of a real font and draws). A glyph's outline is its contours of on and off points, quadratic curves through the off ones; a composite glyph ('é' is an 'e' and an accent) is its parts, moved and scaled. It is filled with the exact area each edge leaves under it in each pixel, summed along the bitmap (the accumulation method of Raph Levien's font-rs) - smooth edges with no sampling. `Fonts` tries several fonts in turn and keeps the glyphs it drew.

**The fonts.** DejaVu Sans Mono (every character as wide as the next, for cells) and DejaVu Sans after it (Hebrew, more Arabic), subsets of Ubuntu's (bug 3), in `fonts/` with their licence (Bitstream Vera's, which asks that it go with every copy; DejaVu's own changes are public domain). They are carried in the programs that draw with them (`ttf::embedded`): a terminal must draw when the file service is the thing that crashed.

**Characters beyond ASCII (K43).** The terminal's grid holds whole characters: `console::Grid` gathers a character's UTF-8 bytes and puts it in one cell when the last arrives; a sequence cut short, a stray continuation, an overlong form or a surrogate is one U+FFFD. A cell is the character's number, a plain integer, so a grid kept across a terminal's crash is still safe to read - `adopt` blanks what is not a character. Four bytes a cell, so the memory init keeps for it is now 192 KiB (`abi::display::KEPT_SIZE`). Selecting in the terminal copies UTF-8. Drawing (`gui::glyphs`, used by `term` and `edit`): ASCII in TheTaaJ's bitmap font as before - every picture the tests compare stays the same - and everything else a TrueType glyph, its capitals as tall as the bitmap font's (9.6 pixels per em for each font pixel), on its baseline, in the middle of its cell, its edges mixed with the cell's colour (`gfx::Format::mix`, `Surface::coverage`). A character no font has is an empty box.

## Bugs

**1. The rasteriser's first glyphs had garbage across their middle.** An 'o' drawn at 24 pixels had full rows through its hole. An edge's area that falls past a row's last pixel belongs to the next row's first, where the edge's other side brings the sum back to zero; I had started the sum afresh on each row, so that area was lost and the next row's sum never came back. Summed through the whole bitmap (as font-rs does), the 'o' has its hole; `an_o_has_a_hole` checks it.

**2. Tests that were wrong, found by running them.** I assumed DejaVu Sans Mono has no Arabic - it has; Hebrew is what only DejaVu Sans has, so the fallback test uses that. A selection's columns are the view's, and the view had scrolled; the wrap test expected a line the view had scrolled away from. Each test now says what the code does, and why.

**3. The whole fonts were too big for the kernel's image.** `make test64` failed `big64-test`'s UEFI boot: "physical memory at 0x100000 is taken by the firmware". The terminal is built into the kernel's image, and with the two whole fonts (1.1 MB) in it the image grew by 1.3 MB - the big-image test's kernel then ended at 0x838000, past 8 MiB, where OVMF keeps memory of its own; the UEFI loader places the kernel from 1 MiB. Group C's ISO then did not fit its 4 MB EFI boot image at all ("Disk full"). The fonts are now subsets - the characters TheTaaJ draws, no hinting, the copyright kept (`fonts/README.txt` has the commands): 227 KB and 27 KB, not 343 KB and 760 KB.

**4. A line typed in `boot64-test` lost seven keys** ("with readonloted x" for "with readonly mv rooted x"), while I was building group C's programs beside the test, at low priority: nothing of this step is on the keys' way (the display, the terminal's line discipline, the shell). Run again (`make test64-again`): passed.

**5. 53 MiB of build output committed.** The new `ttf` crate had no `.gitignore` of its own, as every crate here has (`target/`), and `git add -A ttf` took its `target/` directory into the branch's commits. Found when group C merged this branch: the merge's list of files was the build's. The branch was made again, the same files less that directory, and `ttf/.gitignore` added - `text-editor-2`; the first, `text-editor`, keeps the 53 MiB, and is never merged.

## How I checked it

- **Host**: `gui` (undo and redo, words joined, the saved text known; Shift and the arrows, a drag, a Shift-click, typing over, select all, cut, paste; find round to the start, Ctrl+N, the question edited and dropped; go to line; wrapping - rows, Up and Down, a click, the view following; the glyphs placed on the bitmap font's baseline, the second font, the box), `ttf` (the fonts read, characters to glyphs in both, a monospaced font's widths, an 'l' and an 'o' at size, a composite, sizes, exact areas, curves, broken fonts), `console` (characters whole, broken UTF-8 as U+FFFD, a kept grid's cells checked), `gfx` (colours mixed in proportion in any format, a glyph laid on a surface, cut at its edges).
- **`edit64-test`, `aarch64-edit-test`**: a fifth window, a file of three lines whose first is beyond ASCII: Shift+End selects its 20 characters, copied (26 bytes of UTF-8), pasted at the second line's start, undone, done again; "third" found on line 3; line 1, wrapped; line 3 selected and cut (Ctrl+Shift+X); saved - and on the host the file read back is exactly the first line, it pasted before the second, and an empty third. Then `cat` of the file in the terminal: it loads its fonts and draws.
- `make test64` (stacked on group A, entry 228's): passed but `big64-test` (bug 3), `boot64-test` (bug 4) and `gdb64-test` (gdb's session timed out under the load, as in entry 220). With the fonts made subsets, `make test64-again`: the three passed; and, as the fonts are in what the terminal and the editor draw, `edit64-test`, `aarch64-edit-test`, `screen64-test` and `boot64-uefi-test` again - all passed, the last at the second go (its first typed `with filles`, a key repeated: K?-repeat-under-load).

## What is still missing

- **Chinese, Japanese, Korean, Thai, the Indian scripts**: no font TheTaaJ carries has them - they show as boxes. A font for them (Noto, or GNU Unifont's bitmaps for every character of the first plane) is a choice of size and licence, and the user's to make; then wide cells for CJK in the terminal.
- **Shaping and right to left**: Arabic's letters join, the Indian scripts' combine, and both Arabic and Hebrew run right to left - drawn here one by one, left to right.
- **The editor's window is not resizable yet** (K40 left it), and it has no mouse wheel.

## Testing note

```
make edit64-test
```

| Look for | You should see |
|---|---|
| `build/edit64.log` | `[edit] copied 26 bytes`, `[edit] undone: cursor at line 2, column 1`, `[edit] found: cursor at line 3, column 6`, `[edit] cut 10 bytes`, `[edit] saved utf8: 65 bytes, 3 lines` |
| | `[term] characters beyond ASCII: DejaVu Sans Mono, then DejaVu Sans, 19 pixels per em` |

By hand: `make run64`, `edit notes`; type, Shift and the arrows, Ctrl+Z; `cat` a file with accents in the terminal.

Automated: `make edit64-test`, `make aarch64-edit-test`, `make test64`
