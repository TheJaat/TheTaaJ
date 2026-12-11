# The terminal speaks xterm: control codes, colours, the history (term-1)

*Journal entry #NNN · term-1, written on MaK-WSL, 2026-12-09, at the user's request: "we have to do entire development today only" - K269 (VT100 and xterm's control codes) and K270 (scrollback), the first two of the terminal's items.*

## Why

Until now the terminal knew the control codes a shell sends - new line, carriage return, backspace, tab, form feed - and nothing else. ESC was dropped, so `\e[31m` showed as `[31m`. A program that moves the cursor (an editor, `less`, `top`, a progress bar), clears the screen or colours its output could not be written for TheTaaJ, and none could be ported: every Unix full-screen program speaks xterm's sequences. And what scrolled off the top of the window was gone: a build's first error, a test's output, a long listing could not be read back.

## What it is

- **The `console` crate's `Grid` reads xterm's sequences** (K269), byte by byte, a sequence split across writes as well as whole. The full list is `docs/terminal.md`; in short:
  - **the cursor:** up, down, left, right, to a row and column (CUP), to a column or row, next and previous line; saved and restored (ESC 7/8, CSI s/u);
  - **erasing:** to the end, the start, or all of the line and the screen (EL, ED; ED 3 the history too), characters blanked (ECH);
  - **inserting and deleting:** lines (IL, DL) and characters (ICH, DCH);
  - **a scrolling region** (DECSTBM), with index and reverse index, and SU/SD;
  - **the alternate screen** (1049, and 47 and 1047): the main one kept aside with its cursor, given back as it was;
  - **modes:** the cursor hidden and shown (25), wrapping off and on (7);
  - **SGR:** bold, italic, underlined, inverse and each off again; the 16 colours, the 256 (38;5 and 48;5), 24-bit colour (38;2 and 48;2); reset;
  - **swallowed whole, nothing shown:** OSC (a window's title), DCS, SOS, PM, APC up to BEL or ST; character sets (`ESC ( B`); any CSI sequence not in the list, to its final byte; one cancelled by CAN or SUB.
- **Each cell has a look**, an `Attr`: its two colours and four styles in a u32.
- **`term` draws them.** Each cell is drawn in its colours, with bold, italic and underline made from the bitmap font. Rows beyond ASCII get each cluster's colours. The cursor is not drawn while a program hides it.
  - In **high contrast** (entry 240) every cell is still pale text on black, whatever it asked for: only inverse is kept.
- **The history** (K270): the last 1000 lines that scrolled off the top (`HISTORY_LINES`), in 768 KiB.
  - **Shift+Page Up and Shift+Page Down** move it a page (the rows less one); the **wheel** three lines a click.
  - Any key typed, or any text shown, goes back to the bottom.
  - A line keeps its looks (not its marks).
  - The alternate screen has none: a full-screen program's redraws are not history.
- **Kept through a crash.** The history is part of the grid, which lives in the memory init keeps for the terminal (entry 175), so a terminal that crashes and is started again shows its history too. That memory is now 2 MiB (`abi::display::KEPT_SIZE`, TheKernel).
- **`TERM=xterm-256color`**, set by the shell at its start, as its own variable: programs get no environment yet, and an exported one would make the shell refuse to start any (`commands` in shell.rs). `docs/terminal.md` lists what is understood, and has a terminfo description of the subset for a port that wants one.
- **The screen reader** (`gui/src/spoken.rs`) leaves out what the screen leaves out:
  - strings (a title sent by OSC), and the name after `ESC (`;
  - a sequence cut by a pause in the output is still left out after it, as on the screen.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the sequences are read | In `console::Grid`, pure logic, host-tested | In `term`: not testable on the host, and a second terminal (the serial one) would need its own |
| A cell's look | One u32 beside each cell: 13 bits a colour, 4 styles | A table of looks, each cell an index (as the marks): exact 24-bit colour, but a table to collect when full. A u64: 150 KiB more of kept memory for each terminal. 24-bit colours are kept to 4 bits a channel (4096 colours), which a gradient shows as bands and text does not |
| How much history | 1000 lines (xterm's default is 1024), sharing 768 KiB | More: the history is kept memory, init's, for each terminal |
| How the history is kept | A ring of words: each line its length, then a character and a look per cell, up to its last cell written | Lines of the full width (320 cells): a 1000-line history of 80-column text would take 2.5 MiB |
| Where the history lives | Inside the grid | A structure of its own: `write` would need it threaded through every scroll, or the line handed out through `Damage` (a 2.5 KiB value each time) |
| The grid's size | 1.4 MiB, so `Grid::zeroed` and `reset` | `Grid::new` in a static: 1.4 MiB in `term`'s file (a static that is not all zeros goes in `.data`); and a `Grid` made on the stack (64 KiB) would overflow it. `term` is 33 KB of data, 1.8 MB of bss |
| Erasing | In the current background colour (xterm's `bce`) | Default colours: what `bce` terminals and the terminfo entry promise |
| Reports (`CSI 6 n`, `CSI c`) | Swallowed | An answer would go to the program's keys: the grid has no way to send one. A program that waits for it waits; none here does |
| Going back to the bottom | At any key and any output, as the Linux console | Staying up while output comes: the view would move under the reader |
| Bold and italic | Drawn from the bitmap font: doubled, slanted | Fonts of their own: K272 |

## How it was written

1. The grid first, in the `console` crate: the parser's states, the operations, the alternate screen, the history. Its tests were written from xterm's documented behaviour, including a fuzz test of random bytes.
2. Then `term`: the looks drawn, the view, the keys.
3. Then the kept memory's size, the screen reader, `TERM` and `docs/terminal.md`.

## Bugs

### 1. The screen reader said a title cut by a pause

- **Evidence.** Reading `spoken.rs` for K269: `take` set `escape` back to `None` each time it said something. A program that writes `\e]0;my title` and the BEL after a pause would have had "title" said. And `ESC ( B` (curses sends it often) was said as "B": after ESC only `[` started a sequence, so one more byte was dropped and the `B` kept.
- **Cause.** `spoken.rs` knew CSI sequences only, and treated a pause in the output as the end of a sequence. The terminal does not.
- **Fix.** The escape state is kept across pauses. Strings (OSC, DCS, SOS, PM, APC) are skipped to BEL or ST, and the byte after `ESC (` and the like is skipped too.
- **Proof.** `titles_and_character_sets_are_not_said` in `gui`: a title, a DCS, `ESC ( B` and a cancelled CSI leave "abcdef". A title cut by a pause leaves "g" and then "h".

### 2. An old test wrote a stray ESC

- **Evidence.** `wide_characters_take_two_cells` wrote `"中文\r\x1b"`, then `" "` and `"z"`, and looked for `z` in column 1. With sequences read, `ESC space` is the start of a two-byte sequence, which swallowed the `z`.
- **Cause.** The test was written when ESC was ignored. The ESC had no purpose in it (`tabs_and_unicode_and_control_codes` is the test for ESC being ignored).
- **Fix.** The ESC was taken out of that test. ESC's new behaviour has tests of its own (`strings_and_unknown_sequences_are_swallowed`).
- **Proof.** `cargo test` in `console`: 30 passed.

## How I checked it

- **`cargo test` in `console/`: 30 tests, 15 of them new.**
  - The cursor moves and is kept inside the grid: a count of 0 is 1, and 4294967295 is the edge, not a long loop.
  - Each erase (EL 0/1/2, ED 0/1/2, ECH).
  - Inserting and deleting characters, a wide character cut by them.
  - A scrolling region: line ends, reverse index, IL, DL, SU, SD; regions refused.
  - The cursor saved and restored, with its colours.
  - The alternate screen. The main screen's marks survive a collect, and a grid taken over, while it is aside.
  - The cursor hidden and shown; wrapping off and on.
  - Colours and styles. Numbers missing or out of range make no colour and are used up. Erasing uses the background colour. The palette's corners.
  - Strings and unknown sequences swallowed, split anywhere across writes; CAN; ESC ESC; too many numbers; a full reset.
  - **No bytes make it panic.** 4000 rounds of 64 random bytes and pieces of sequences, on a 13x7 grid resized and taken over now and then. After each, the cursor, the region and the parser's state are checked, and every cell of the screen and the history is read. Then four grids whose whole memory is random, taken over and written to.
  - The history: lines kept with their looks, the view, marks dropped, `ED 3`. It is bounded by lines (1050 written, the last 1000 kept, from 49) and by words (full-width lines: as many as fit).
  - A kept grid: half a sequence, a region and saved cursors out of the grid, and an unreadable history are all put right; a sound history is kept.
- **`cargo test` in `gui/`: 134 tests**, the screen reader's new one among them.
- **The boot tests**, under the lock: boot64-test (with smp64-test), gui64-test, languages64-test, speech64-test, aarch64-test and aarch64-gui-test - all passed (18 min 35 s). touched-parts.py picks boot64-test and aarch64-test; the other four are the ones that draw or read the terminal.
- **The colours on the screen** - a new check at the end of gui-test.sh, both machines:
  - the shell runs `printf "\033[41m   \033[0m\n"`: three cells on xterm's red (205,0,0);
  - in the picture after high contrast is off again there are 324 pixels of that red (the cells not covered by another window), and none in the picture while it is on;
  - gui64-test and aarch64-gui-test: "the terminal's red cells (K269): 324 pixels in colour, 0 in high contrast".
- Not run: `make bigendian-console` (Miri on s390x) - this machine has no Miri, and the part passes without it; the heavy new tests are marked `cfg_attr(miri, ignore)`.

## Not done

- **Reports** (`CSI 6 n`, `CSI c`): the terminal cannot answer a program yet.
- **The mouse** (xterm's reports, 1000 and on): K273.
- **Bold and italic beyond ASCII**, and faces of their own: K272.
- **24-bit colour is kept to 4 bits a channel.**
- **Programs get no `TERM`**: the shell has it, but programs get no environment until spawn passes one (the libc lane's).
- **Keypad and cursor-key modes** (`ESC =`, `CSI ? 1 h`): the keys are always sent the same way.
- **Double-width and double-height lines** (`ESC # 3`...): swallowed.
- **Search in the history**: K274.

## What I learned

- A static that is not all zeros goes in the program's file whole. A grid of 1.4 MiB would have been in `term`'s file and on every disk.
- A fuzz test is cheap here: 4000 rounds of a parser on a host take 0.7 s.

## Testing note

- `cargo test` in `console/` (the grid, its sequences, its history) and in `gui/` (the screen reader).
- gui64-test and aarch64-gui-test say "the terminal's red cells (K269): N pixels in colour, 0 in high contrast".
- On TheTaaJ, in the terminal: `printf "\033[1;31mred\033[0m\n"`. Scroll back with Shift+Page Up or the wheel.
- `docs/terminal.md` is the list of what the terminal understands.
