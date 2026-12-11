# The terminal answers reports, and has the application modes (term-6)

*MaK-WSL/desktop, 2026-12-10. Stacked on `stop-1`. The rest of K269 and K273 that needs no other lane.*

## Why

K269 and K273 (`docs/items/era-19.md`) were built in term-1 to term-3 except for a few things a ported full-screen program asks of a terminal before it draws anything:

- where the cursor is (`CSI 6 n`) and what the terminal is (`CSI c`): until now swallowed, so a program waiting for the answer waited for nothing;
- the cursor keys and the keypad in the application's form (`CSI ? 1 h`, `ESC =`), which vi, less and the like set;
- bracketed paste (2004) and focus reports (1004);
- any-motion tracking (1003).

## What it is

- **`console`** (the grid; host-tested):
  - Reports: `CSI 5 n` → `CSI 0 n`; `CSI 6 n` → `CSI row ; column R` (from 1); `CSI c` and `CSI 0 c` → `CSI ? 1 ; 2 c` (a VT100 with advanced video); `CSI > c` → `CSI > 1 ; 10 ; 0 c`. Other numbers are not answered.
  - The answers are kept in the grid (`replies`, at most `REPLIES_MAX` = 128 bytes) until the terminal calls `take_replies`. An answer that does not fit is dropped whole, so a program that asks without end costs no memory and never gets half an answer. They are cleared on `reset`, and when a grid is adopted after a crash: answers meant for the old program are not the new shell's.
  - New modes: `CURSOR_KEYS` (DECCKM, `?1`), `KEYPAD` (`ESC =`, `ESC >`), `PASTE` (`?2004`), `FOCUS` (`?1004`), `MOUSE_MOTION` (`?1003`). All are in `MODES`, the mask a grid found after a crash is kept to, and all are ended by `ESC c`.
  - 1003 is one tracking mode with 1000 and 1002: setting any one replaces the others, and resetting any one ends the reports, as in xterm. `Mouse` has a `motion` field, and `Report::Motion` is encoded as xterm's 35 ("no button", moving).
- **`term`**:
  - After each piece of a program's text, the grid's answers are sent to that pane's keys, past the line discipline, as the mouse's reports are. Log line: `[term] window W: pane P answered a report (N bytes)`.
  - DECCKM: the cursor keys' `ESC [ x` become `ESC O x` (A-D, H, F).
  - DECKPAM: the keypad's digits, `.`, `+`, `-` and `*` send `ESC O` and xterm's letter, whatever Num Lock says, and the key's own bytes are dropped. The keypad's Enter and `/` come from the input service as the main keys' codes (`input/src/evdev.rs` maps them so), so they stay `\r` and `/`.
  - 2004: a Ctrl+Shift+V paste is sent between `ESC [ 200 ~` and `ESC [ 201 ~`. Log line: `the paste bracketed`.
  - 1004: `ESC [ I` or `ESC [ O` goes to the pane that has the keys when the window gains or loses them. Log line: `a focus report for the program (in|out)`.
  - 1003: a move with no button held over a pane whose program asked is reported, one report a cell.
- `docs/terminal.md`: the tables and the mouse section.

## Bugs

None found while building it. One limit found, not a bug in this branch:

### 1003's moves with no button held do not reach the terminal (open; the desktop's)

- **Evidence.** `gui/src/desktop.rs`, `Desktop::pointer`: `response.deliver` is set only from a press on a window's content (`Part::Content`, which also sets `grab`) until the release (`buttons == 0` clears `grab`). A move with no button held is never delivered to any window.
- **Cause.** The desktop was written for clicks and drags. No program needed hover moves until now.
- **Fix.** Not here: the window manager is Track F's. The terminal's side is done and tested on the host. A proposal for the coordinator is below. Until it is taken up, 1003 behaves as 1002.
- **Proof.** `console`'s test `reports_and_modes_of_term_6` checks 1003's mode and its encoding (`ESC [ < 35 ; 5 ; 3 M`).

## How I checked it

- `console`'s host tests: 34 pass, among them the new `reports_and_modes_of_term_6`. It checks:
  - each report's answer and their order;
  - that other numbers are not answered;
  - multi-digit positions;
  - a hundred `CSI 6 n` in a row: whole answers only, never over 128 bytes;
  - every new mode set, reset and ended by `ESC c`;
  - 1003 against 1000;
  - `Report::Motion` given only under 1003.
- `gui`'s host tests: 152 pass.
- `term` builds for x86_64 and AArch64 (`cargo build --release`, both targets). No full `make iso64` in this tree: by day no boot, and the night run builds it.
- `kernel64/scripts/gui-test.sh` (TheKernel), after the mouse-report steps:
  - `printf "\033[5n"; stty raw 1`: the terminal must log `answered a report (4 bytes)`, and the shell's raw read must print `raw: 1b 5b 30 6e`;
  - `printf "\033[?1h"; stty raw 1`, then Up: the raw read must print `raw: 1b 4f 41`.
- **Boot tests: for the night** (the user's rule: no boot tests by day):
  - `gui64-test` and `aarch64-gui-test`: the new steps and checks above, and the rest of the terminal's checks unchanged;
  - `edit-test`: the editor runs in the terminal and uses its keys.

## Not done

- **24-bit colour at full depth.** Colours are still kept to 4 bits a channel. A cell's look is one `u32` (two 13-bit colours and the style bits). 24 bits a colour needs a `u64` look, which would double the looks in the grid, in its history (two words a cell become three) and in the memory init keeps for the terminal. That is a change of the kept memory's layout, worth a branch of its own.
- **`TERM` for programs.** The shell sets `TERM=xterm-256color` for itself and its scripts. Programs it starts get no environment yet (`commands` in `shell.rs`), and exporting it would make the shell refuse to start them. This waits for programs to get an environment, which is not this lane's.
- The keypad's Enter and `/` in the application's form: the input service gives them the main keys' codes.

## For the coordinator

- K269 and K273: everything is built except 24-bit colour at full depth and `TERM` for programs (both under Not done).
- **For Track F (the desktop):** for 1003, `Desktop::pointer` would deliver a move with no button held to the window under the pointer, when that window is focused, or always. It would be delivered as today's `Pointer` event with `buttons` 0. The terminal ignores such moves unless a pane's program asked for 1003. Other programs would need checking for a `Pointer` with `buttons` 0 that comes without a press before it.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `console`'s host tests: 34 pass, among them the new `reports_and_modes_of_term_6`. It checks:
  - each report's answer and their order;
  - that other numbers are not answered;
  - multi-digit positions;
  - a hundred `CSI 6 n` in a row: whole answers only, never over 128 bytes;
  - every new mode set, reset and ended by `ESC c`;
  - 1003 against 1000;
  - `Report::Motion` given only under 1003.
- `gui`'s host tests: 152 pass.
- `term` builds for x86_64 and AArch64 (`cargo build --release`, both targets). No full `make iso64` in this tree: by day no boot, and the night run builds it.
- `kernel64/scripts/gui-test.sh` (TheKernel), after the mouse-report steps:
  - `printf "\033[5n"; stty raw 1`: the terminal must log `answered a report (4 bytes)`, and the shell's raw read must print `raw: 1b 5b 30 6e`;
  - `printf "\033[?1h"; stty raw 1`, then Up: the raw read must print `raw: 1b 4f 41`.
- **Boot tests: for the night** (the user's rule: no boot tests by day):
  - `gui64-test` and `aarch64-gui-test`: the new steps and checks above, and the rest of the terminal's checks unchanged;
  - `edit-test`: the editor runs in the terminal and uses its keys.
