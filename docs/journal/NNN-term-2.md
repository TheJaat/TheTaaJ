# The terminal zooms, finds and follows links (term-2)

*Journal entry #NNN · term-2, written on MaK-WSL (Track B), 2026-12-09, in the night of heavy development the user asked for ("all planned items get their next real step tonight"). K272 (fonts and zoom) and K274 (search and links). Stacked on `shell-5` (itself on `term-1`): it changes `shell.rs` after shell-5 did, and the terminal after term-1.*

## Why

The terminal drew ASCII in the 5x8 bitmap font only, at a whole scale: one size per screen, nothing in between, and bold and italic only as the bitmap font could fake them. And the history that term-1 kept (K270) could only be scrolled through by eye: a build's error 600 lines up had to be found by reading. Paths and addresses on the screen were text, nothing more.

## What it is

- **Zoom (K272).** Ctrl+= (or Ctrl+plus, the keypad's +) and Ctrl+- step through DejaVu Sans Mono's sizes, 10 to 48 pixels per em (`gui::terminal::ZOOM_SIZES`); Ctrl+0 goes back to the bitmap font.
  - In the TrueType face ASCII is drawn by TheTaaJ's own rasteriser too (`Glyphs::set_size`, `Glyphs::draws`): the font is already in every program that draws text (`ttf::embedded::MONO`, for the characters beyond ASCII since K43), so nothing is added to the image.
  - The cell is the font's own advance and line (`gui::terminal::mono_cell`): 12x25 at 20 pixels per em.
  - The window keeps its size; the grid takes as many cells as fit (`gui::terminal::zoomed`, `Grid::resize`), as a resized window does.
  - **The bitmap font stays the default**: at its scale it is sharp, and the boot tests count the terminal's text by its exact colour, which an antialiased glyph's edges are not. The text console of the kernel and the serial terminal never had TrueType and keep the bitmap font.
- **Bold and italic for K269's attributes**, made from the regular face (`Glyphs::set_style`): bold drawn twice, size/16 apart; italic each row moved right a fifth of its height above the baseline. Also for characters beyond ASCII in the bitmap face, which had neither.
- **Search (K274).** Ctrl+Shift+F opens a bar over the bottom row. What is typed is looked for in the screen and the history (`Grid::find`, `Grid::lines`, `Grid::line_at`), newest first, ASCII's case ignored. The match is selected and the view moved to it (`Grid::view_of`). Enter/Up go further back, Down further on, Escape closes; "(not found)" when there is no more that way.
- **Links (K274).** Ctrl+click on a path or an address (`gui::terminal::link_at`):
  - a path is sent to the shell (`abi::stream::OPEN`, TheKernel), which opens it by its kind (`opener` in `shell.rs`): a directory in `fileman`, a picture in `view`, anything else in `edit`, in the background;
  - an address is copied to the clipboard and the log says "there is no browser yet" (K235).
- **One rule for swallowed keys.** A key the terminal takes by its code (Shift+Page Up, Ctrl+=, Ctrl+Shift+F) has its bytes dropped: the next event, if it is bytes. term-1 matched Page Up's own bytes; the zoom keys' bytes are not known in advance (Ctrl+- is 0x1F on some layouts, nothing on others).

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The default face | The bitmap font; TrueType one key away | TrueType by default: the boot tests count text pixels by colour, and antialiasing changes them; the 5x8 font is sharper at 2x |
| Bold and italic faces | Made from the regular one | DejaVu Sans Mono Bold/Oblique built in: 0.5 MB each in the kernel's image, which is near the UEFI loader's limit (fonts/README.txt). On the disk: a font loaded later than the first bold letter drawn |
| The zoom's window | Kept; fewer or more cells | The window resized: the first terminal's place is the display's (`gui::terminal::place`), and Track F is changing the display tonight |
| A chosen size kept | Not kept (Ctrl+0 is the default) | A setting read at start: needs a settings handle for `term` from init - a later step |
| Opening a path | The shell decides (`abi::stream::OPEN`), as it starts the panel's programs (`LAUNCH`) | The terminal starting programs: it has no right to; the shell does, and its jobs are listed by `jobs` |
| The program for a file | By the name's ending, in the shell (`opener`) | A table of kinds: there is none yet on TheTaaJ; when the desktop has one, `opener` reads it |
| An address | Copied, and logged | Opened: no browser (K235) |
| Search's matches | The current one selected | Every match on the screen marked: a second colour layer in the terminal's drawing; next step |

## Bugs

### 1. The italic test looked at the wrong end of the 'l'

- **Evidence.** `a_sized_face_draws_ascii_too_in_its_styles` failed: the foot of the italic 'l' was as far right as its top.
- **Cause.** DejaVu Sans Mono's 'l' has a tail to the right at its foot, so "the top is right of the foot" is not true of it even upright. The code was right; the test's idea of the letter was not.
- **Fix.** The test compares the italic 'l' with the upright one: its top moved right, its foot (on the baseline) hardly at all.
- **Proof.** `cargo test` in `gui/`: 139 passed.

### 2. The first search test asked for a line that was not there

- **Evidence.** `a_search_finds_text_in_the_history_and_on_the_screen` failed: found at line 0, the test wanted line 1.
- **Cause.** A grid of two rows with one line written has no history: the text is on line 0. The test's expectation was written for a history that the input did not make.
- **Fix.** The test asks for line 0, and then for the next match back on the same line (column 3).
- **Proof.** `cargo test` in `console/`: 32 passed.

## How I checked it

- **`cargo test` in `console/`: 32** (2 new: the search, newest first, both ways, no wrapping, case; the view of a line shows it).
- **`cargo test` in `gui/`: 139** (5 new: the zoom's steps and ends; DejaVu's cell at 20 px, 12x25, and sane at every size; a zoomed place keeps its window, and back to the bitmap font is where it started; links found where clicked, with the punctuation after them left out; a sized face draws ASCII, bold has more ink, italic slants).
- **`cargo test` in `kernel/abi`**: `an_open_names_a_path_and_nothing_else` (no blank, quote, control or relative path gets through: the shell quotes the path in single quotes).
- **gui64-test** (and aarch64-gui-test), new steps in `gui-test.sh`: Ctrl+= says "zoom: DejaVu Sans Mono 20 pixels per em, cells 12x25", Ctrl+0 "the bitmap font, cells 12x20", Ctrl+Shift+F and "printf" find the `printf` typed earlier.
- **boot64-test**: the shell's changes (the marked lines).

## Not done

- Every match highlighted, not only the current one.
- The zoom and a chosen face kept across a restart (a setting).
- Real bold and italic faces (on the disk, loaded at the first use).
- Links underlined when the pointer is over them: the window is not told where the pointer is unless a button is down.
- Ctrl+click tested on the screen by a boot test: `link_at` and `abi::stream::opened` are tested on the host, the shell's `opener` by reading; the click's place depends on the row the text lands on.

## For the coordinator

Item rows (on `spawn-1`) to get "Built on branch term-2": **K272**, **K274**.

## Testing note

- On TheTaaJ, in the terminal: Ctrl+= and Ctrl+- zoom, Ctrl+0 back. Ctrl+Shift+F, type a word that scrolled away, Enter for the next one back, Escape. `echo /bin` then Ctrl+click `/bin`: the file manager opens on it.
- gui64-test's log says "[term] window 1: zoom: DejaVu Sans Mono 20 pixels per em, cells 12x25" and "[term] found \"printf\"".
- `cargo test` in `console/` and `gui/`.
