# The terminal's tabs, panes and mouse (term-3)

*Journal entry #NNN · term-3, written on MaK-WSL (Track B), 2026-12-09, in the night of heavy development the user asked for. K271 (tabs and split panes) and K273 (the mouse in the terminal). Stacked on `term-2`: the terminal's event loop it rewrites is term-2's.*

## Why

One terminal window held one shell. A second shell meant `terminal`, a second window of a fixed small size; two commands side by side, or a build in one tab and an editor in another, were not possible in one place. And the mouse could only drag a selection, which then needed Ctrl+Shift+C; a program that wanted the mouse - a pager, an editor, a file manager in the terminal - could not have it.

## What it is

- **Panes (K271).** The terminal's state per shell is now a `Pane`: its grid, what of it is drawn, its channels, line discipline, held keys, view, selection and search, its place in the window. The first pane is the terminal's own shell; its grid is still the one init keeps through a crash.
- **Tabs.** Each tab is a list of panes side by side (`gui::terminal::layout`: equal widths, the last takes the rest, a line between them). With more than one tab a bar across the top shows them.
  - Ctrl+Shift+T a new tab; Ctrl+Shift+D a pane beside; Ctrl+Page Up/Down between tabs; Ctrl+Shift+W closes the pane with the keys (not the first); a click gives a pane the keys, or on the bar chooses a tab.
  - `exit` in a pane's shell closes the pane, and its tab if it was the tab's last.
  - Each pane is told its own size (`stty size`); zoom and high contrast are the window's.
- **How a pane gets a shell.** The terminal cannot start programs. It asks the shell with the keys, on that shell's keys, with `abi::stream::PANE` ("\0pane\0", like the panel's LAUNCH). The shell starts a shell as `terminal` does (`open_pane`) and sends its screen's and keys' ends back on its own screen, in **display message 22, `PANE`** (TheKernel `abi::display::PANE`; `idl/display.idl`, `idl/abi.lock`). 19 to 21 are taken on branches not yet merged (mailbox, MaK-WSL 10); this branch announces 22 there.
- **The mouse (K273).**
  - A double click selects a word (`gui::terminal::word_at`: letters, digits and a path's or an address's characters, so a path is taken whole).
  - A drag's selection and a double click's word are copied to the clipboard when the button comes up.
  - xterm's mouse reports: `CSI ? 1000 h` (presses and releases), `1002` (and drags), `1006` (SGR's form) are kept in the grid's modes (`Grid::mouse`; kept through a crash, as the other modes); `console::Mouse::encode` writes the reports. While a program has asked, the clicks, drags and wheel go to it as keys - straight to its shell's keys, not through the line discipline, as a program that asks for the mouse reads raw keys. Shift with the pointer selects and scrolls as before, as in xterm.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Who starts a pane's shell | The shell, asked on its keys; the channels back in a display message | The terminal itself: it has no right to start programs, and should not get one |
| The message's number | 22, announced in the mailbox | A new protocol between terminal and shell: one message, on the channel that already carries the shell's display messages |
| Which shell is asked | The one with the keys | Always the first: a busy first shell would still answer (marks are handled at once), but a pane's shell is its user's |
| How many | 4 shells a window (`PANES_MAX`) | No limit: each pane is 1.7 MiB of the terminal's memory |
| A crash | The first pane's grid kept (init's 2 MiB); the others lost, their shells end | All kept: init would keep 7 MiB for the terminal, for a case (a terminal crash with tabs open) that should not happen; a later step if wanted |
| Layout | Panes side by side, equal | Any split, nested: more code than the item's need tonight; side by side covers "two commands at once" |
| Mouse modes | 1000, 1002, 1006 | 1003 (any motion): the window is told of the pointer only while a button is held (`gui::protocol::Event::Pointer`) |
| Copy on select | Yes, to the one clipboard | A second "primary" selection as X has: TheTaaJ has one clipboard |

## Bugs

### 1. A grid kept at another size was thrown away after a crash

- **Evidence.** Found reading `main` while giving panes their own sizes: `adopt(place.columns, place.rows)` refuses a grid of any other size, and the first pane is smaller than the window when there are tabs or panes - and was since term-2 when zoomed (Ctrl+=).
- **Cause.** `adopt` was written when the grid was always the window's size.
- **Fix.** The kept grid is taken over at its own size, which `adopt` checks is a sound one, and then resized to the window's - as a window resize keeps text (in term-2's branch, where the zoom first made the sizes differ).
- **Proof.** boot64-test's terminal crash ("the text on the screen was kept"), with the change.

### 2. The pane being closed was borrowed twice

- **Evidence.** The build: `cannot use focus because it was mutably borrowed` at `close_pane(..., &mut focus, focus)`.
- **Fix.** The pane's number copied first.

### 3. The mouse report's check read the screen's text in the log

- **Evidence.** The first aarch64-gui-test: `FAIL: a click did not come to the program as xterm's mouse report (K273)`. The log has `[display] left button at (600, 500)` and then at once `[shell] ran "stty raw 2"`: the raw read got its two keys and ended. But `raw: 1b 5b 4d ...` was not in the log.
- **Cause.** `stty raw`'s answer goes to the terminal's screen. In the boot test (no display) the screen is the serial line; in the GUI test it is the window, which the log does not see.
- **Fix.** The terminal logs each press and release it reports (`[term] a mouse report for the program: press of button 0 at column C, row R, xterm's form`). The test reads that, and checks that `stty raw 2` ended after the release's report. (Its first form looked for the end within three lines of `stty raw 2`'s; the two reports' lines put it four lines on.)
- **Proof.** gui64-test and aarch64-gui-test, rerun.

## How I checked it

- **`cargo test` in `console/`**: 33 - `mouse_reports_are_asked_for_and_encoded` (1000 then 1002 then 1006; kept through `adopt`; turned off; xterm's first form and SGR's, presses, releases, drags, the wheel, a column past 223).
- **`cargo test` in `gui/`**: the layout (no bar for one tab, two panes share the width, nothing lost to rounding, a pane's cells) and `word_at`.
- **`make idl-check`**: the display protocol with `Pane 22`; `cargo test` in `protocols/`.
- **gui64-test and aarch64-gui-test**, new steps: Ctrl+Shift+T opens a tab and its shell takes "echo in tab two"; Ctrl+Page Up and Down; Ctrl+Shift+D splits; `exit` closes the pane; Ctrl+Shift+W the last; `printf "\033[?1000h"`, `stty raw 2`, a click: the terminal's log of a press and a release in xterm's form, and `stty raw 2` ended by them.
- **boot64-test** (the shell's changes, the terminal's crash).

- **Where the boot tests ran:** on one detached merge of term-3, shell-6 and toolkit-1 in TheTaaJ-desktop (66a4ad70, TheKernel cb8a915), under the lock. boot64-test, gui64-test, edit64-test, aarch64-test, aarch64-gui-test and aarch64-edit-test all passed, the last run after bugs 1-3 of the three journals were fixed. The branches change different files, apart from merges of shell.rs and gui-test.sh where each side was kept whole.

## Not done

- Panes above one another, and nested splits.
- Moving the keys between panes by the keyboard (only a click does).
- The other panes' grids kept through a crash.
- Bracketed paste (2004), focus reports (1004), any-motion tracking (1003).
- A double-click's word selected in the history's view only as the view shows it (it is: the view's cells), not across a wrapped line.

## For the coordinator

Item rows (on `spawn-1`) to get "Built on branch term-3": **K271**, **K273**. Display message 22 (`PANE`) is announced in the mailbox.

## Testing note

- On TheTaaJ, in the terminal: Ctrl+Shift+T, Ctrl+Shift+D, Ctrl+Page Up/Down, click a pane, `exit`. Double-click a word: it is on the clipboard (Ctrl+Shift+V).
- `printf "\033[?1000h"; stty raw 2`, then click: the report's bytes. `printf "\033[?1000l"` to stop.
- gui64-test's log: "[term] window 1: pane 1 opened ... in tab 2 of 2", "[term] a mouse report for the program: press of button 0".
