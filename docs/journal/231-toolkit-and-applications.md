# A toolkit, pictures, and the first applications

*Journal entry #231 · a step, MaK-WSL/desktop's group D of 2026-11-29: K118 (a toolkit to build applications with), K122 (PNG and JPEG decoders, fuzzed) and K121 (the first applications), written on MaK-WSL.*

## Why

A program with a window drew everything itself: counter its two buttons, edit its rows. Each new application would have done it again - a text field's cursor, a list's scrolling, which button the keyboard is on. And there was no way to show a picture, nor any program but the terminal, counter and the editor.

## How it works

**The toolkit (K118, `gui::widgets`, tested on the host).** What applications are made of, each a piece of logic that says what happened and draws itself with the theme:
- *Layout*: a rectangle cut into rows or columns of fixed sizes and shares (`column`, `row`, `inset`) - the last share takes what rounding leaves, so nothing is a pixel short.
- *A text field*: a cursor, typing over a selection (Shift with the arrows, Ctrl+A), scrolled sideways to keep the cursor in sight, a click putting the cursor at the nearest place.
- *A list*: a selected row kept in sight; Up, Down, the pages, Home, End, the wheel; a click selects, a click on the selected row (or Enter) chooses it; a scroll bar when the rows do not all fit - a press on its track pages, its thumb can be dragged.
- *A menu*: a list in a box opened where it is asked, pushed back inside the window; Enter or a click chooses, Escape or a press outside closes. *A dialog*: a message and a row of buttons; Escape is the last one's answer.
- *A form*: the widgets of a window, and which has the keyboard's focus - Tab forward, Shift+Tab back, a press on one gives it the focus, labels never have it; keys go to the focused one, the pointer to the one under it; it says what happened to which (`FormEvent`).
- Text beyond ASCII in any of them comes from DejaVu (`text_line`, entry 228's glyphs).
- `taaj::app`: what every application's window does - its events as keys (the editor's own decoder), pointer reports, Escape by its key code, Shift as told - and a form drawn on it.

**Pictures (K122, the new crate `image`).** Our own decoders, for files anyone may have written: every read checked, every size bounded (`Limits`: 16384 a side, 64 megapixels) before memory is taken, a broken file an `Error`.
- *DEFLATE* (`inflate`): stored, fixed and dynamic Huffman blocks, decoded as zlib's reference `puff` does; an output past what was asked for is refused, so a few bytes cannot claim gigabytes; the zlib wrapper's header and Adler-32 checked.
- *PNG*: the chunks and their CRCs; every colour type (grey, RGB, palette, grey with alpha, RGBA) and bit depth (1 to 16); the five filters; Adam7 interlacing; tRNS; a critical chunk not known refused.
- *JPEG*: baseline and progressive, Huffman-coded, one component or three (YCbCr, or RGB under an Adobe marker), any sampling, restart intervals; the progressive refinement scans as T.81's annex G has them; stb_image's integer inverse DCT in 64-bit arithmetic; chroma enlarged linearly, as libjpeg's "fancy" upsampling.
- `Picture::fitted`: a picture made as small as fits, its proportions kept, each new pixel the average of those it covers.
- `fuzz/`: `png` and `jpeg` targets (K189's harness), started from the crate's test pictures.

**The applications (K121).** On the toolkit, in the panel's menu (but `view`, which needs a file):
- `calc`: the sum and its value; buttons or keys; Enter or = works it out with the usual precedence (`gui::calc`, 64-bit floating point, twelve significant digits shown); Escape clears; Ctrl+Shift+C copies the value.
- `settings`: the pointer's speed, high contrast, the magnifier, the keyboard's layout - each a row of buttons asking the window server (`Request::Setting`, as the shell's `display` commands; settings are preferences, any window may ask).
- `view FILE`: a PNG or JPEG fitted to the screen; `+` at its own size, the arrows to move round it, `-` back. Given the files to read only (`VIEW_PROGRAMS`).
- `fileman [DIR]`: the entries, directories first; beside the list what is selected - a picture small, a text's first line, a directory's count; Enter goes in, Backspace up; Delete, or the right button's menu, removes a file - after a dialog asks.
- `edit` draws its rows and status line through the toolkit (`text_line`); its editing stays `gui::text`'s. The terminal window is K115's and K44's.

## Bugs

**1. The JPEG decoder overflowed on broken files.** The test that flips every byte of a JPEG found `attempt to add with overflow` in the inverse DCT: a broken file's coefficients, multiplied by its quantisation, are anything, and stb_image's 32-bit sums overflow. A real file's never do. Now the dequantised coefficients are kept to what a real picture's can be (±2^20) and the transform sums in 64 bits.

**2. Tests that were wrong.** A test's hand-made zlib streams were not what zlib makes: the vectors are now Python's `zlib.compress`, and a dynamic-code block is the repository's own user guide compressed (`image/testdata`). The calculator showed 1/3 with eleven digits, counting the 0 before the point as significant. A click 17 pixels into a field was taken for the right half of a 12-pixel cell. Each now says what the code does.

**3. The boot test's own mistakes, found by running it.** The applications' steps made the edit test longer than its two minutes: the AArch64 boot ended after `calc`, and the time is now four. `keys` types letters and spaces only, so `view pics/pic.jpg` arrived as `view picspicjpg` - the slash and the dot are now typed as keys of their own. And `view` and `fileman` say a path as it was given (`pics`, not `/pics`), which the checks now expect.

**4. The merge tool stopped at the test pictures.** `tools/merge-item.py` reads the branch's diff as text, to number its entry; the raw pixels in `image/testdata` (`.rgb`, `.rgba`) have no zero byte, so git took them for text and put their bytes in the diff, and one was not UTF-8 - a `UnicodeDecodeError` before anything was merged. `image/.gitattributes` marks the test data binary: git says "binary files differ", as for any picture.

## How I checked it

- **Host**: `image` (21 PNG files of every type, depth, filter and interlacing, decoded exactly; five JPEGs - baseline 4:4:4 and 4:2:0, progressive 4:2:0 and 4:4:4, grey - within a mean of 2 of libjpeg-turbo's pixels; every byte of a PNG and two JPEGs flipped, every length cut, thousands of random streams inflated: errors, never a panic; limits; fitting), `gui` (layout; the field, the list and its scroll bar, the menu, the dialog, the form's focus and events, drawing; the calculator's precedence, errors and numbers), the test pictures made by `sharp` (libvips, libjpeg-turbo) and by a PNG writer of the test's own.
- **`edit64-test`, `aarch64-edit-test`**: `calc` works out 12+3*4; `view` decodes a JPEG and shows it at its own size; `fileman` lists a directory, previews the JPEG, asks, removes it - and on the host the file is gone from the disk, the PNG beside it kept; `settings`' first button sets the pointer's speed through the display.
- `make test64`: all passed.

## What is still missing

- **A menu bar** and **a tree view** are not in the toolkit yet; **icons** (K122 was for them) are not drawn anywhere yet.
- **`edit` on the toolkit's widgets**: it draws through the toolkit, but its find and go-to questions are still its status line, not a dialog with a field.
- **`view` and `fileman` start nothing**: a program cannot start another (only the shell may), so `fileman` previews a picture rather than opening `view`.
- **GIF, WebP**; **12-bit and arithmetic-coded JPEG**.

## Testing note

```
make edit64-test
```

| Look for | You should see |
|---|---|
| `build/edit64.log` | `[calc] 12+3*4 = 24`, `[view] pic.jpg: 37x29, shown at 37x29`, `[fileman] removed pics/pic.jpg`, `[display] a window asked for a setting: 15 0` |

By hand: `make run64`, click "TheTaaJ" in the band, choose calc, fileman or settings; `view` a picture copied in with `tfstool put`.

Automated: `make edit64-test`, `make aarch64-edit-test`, `make test64`
