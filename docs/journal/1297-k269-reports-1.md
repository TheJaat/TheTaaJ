# k269-reports-1 (M8, K269): DECRQSS, the tab stops' report, DECST8C, 1049's origin mode, a blinking cursor

*Journal entry · TheJat-WSL, 2026-12-23. On k273-wrap-word-1 (0da1ea47c). TheTaaJ: console (two DCS states, `dcs_done`, `report_stops`, DECST8C, MAIN_ORIGIN, tests), gui (`gui::terminal::blink_shown`, `blink_next`, BLINK_TICKS, a test), term (the blink), docs/terminal.md. No kernel change. These are K269's leftovers from its row ("a blinking cursor; DECRQSS") and from the audit (the tab stops' report, DECST8C, 1049 saving origin mode). DECSLRM is still left.*

## Why

A program may ask the terminal how something is set before it changes it, so that it can put it back. vim, tmux and neovim use DECRQSS for this: `ESC P $ q SP q ESC \` asks for the cursor's shape and `$ q m` for the pen. Before this branch, every DCS string was swallowed and none was answered, so each such program waited for its timeout. vttest's "report tab stops" asks `CSI 2 $ w` and also waited.

DECSCUSR (term-27) already stored the odd shapes as "blinking", but the cursor never blinked. Programs ask for a blinking bar in insert mode (vim's `t_SI`, fish), so that the mode can be seen.

xterm saves origin mode with the main screen's cursor when 1049 switches to the alternate screen, as DECSC does (term-27 added that to DECSC). Our 1049 saved the place and the pen only, so a program that set DECOM in the alternate screen left it set on the main one after it quit.

## What changed

- **console, DCS:** `ESC P` now enters a DCS state instead of the shared "string" state. The state keeps up to DCS_MAX (16) bytes in the OSC buffer. BEL or ST ends the string; CAN or SUB cancels it; an ESC that is not ST ends it and starts a new sequence, as for OSC. At its end, `dcs_done` answers DECRQSS:
  - `SP q` (the cursor's shape): `ESC P 1 $ r N SP q ESC \`, with N the stored 0-6.
  - `m` (the pen): `ESC P 1 $ r 0;...m ESC \`, the SGR that `kept_look` writes for a kept screen.
  - `r` (the scrolling region): `ESC P 1 $ r T;B r ESC \`.
  - Any other setting: `ESC P 0 $ r ESC \`.
  - Any other DCS (XTGETTCAP `+q`, sixel) and a string longer than DCS_MAX: nothing.
  The answer is built from the grid's own numbers only, never from the question's bytes (term-22's rule for OSC answers). A program cannot make the terminal type text back to the shell.
- **console, CSI:**
  - `CSI 2 $ w` (DECRQTSR) is answered with DECTABSR, `ESC P 2 $ u 1/9/17... ESC \`: each stop's column from 1, within the screen's width. A list that does not fit the replies' 128 bytes is not answered, rather than cut short. A 320-column screen has 40 stops, which is too many.
  - `CSI ? 5 W` (DECST8C) sets a stop every 8 columns again.
- **console, 1049:** the main screen's origin mode is saved in a new mode bit, MAIN_ORIGIN (bit 17), and set back on leaving the alternate screen. It is a mode bit, as SAVED_ORIGIN is, so LAYOUT stays as it was. A terminal that does not know the bit drops it at `adopt` (the MODES mask).
- **gui::terminal::blink_shown(since, now)** and **blink_next(since, now)** handle the timing: a blinking cursor is shown for BLINK_TICKS (50 ticks, half a second) and hidden for as long, counted from `since`. `blink_next` gives the tick of the next change, always after `now`, and does not overflow.
- **term:**
  - Only the pane with the keys blinks, and only while the window has them (`Event::Focus`). The other panes' cursors stay steady.
  - A key or output in that pane shows the cursor again at once and starts the count again, as xterm does.
  - The event loop's deadline includes the next change, so the loop wakes for it. `Marks::cursor_off` hides the cursor in `sync` the same way DECTCEM does, so only the cursor's cell is drawn again.
- **docs/terminal.md:** rows for HTS, TBC, DECST8C, DECRQTSR, DECSCUSR (with the blink), DECSTR and DECRQSS. The CHT row no longer says that setting stops is not done (term-26 did it). The 1049 row mentions origin mode.

## Bugs

1. **The fuzz invariant on the parser's state was out of date.** `no_bytes_make_it_panic` asserted `g.escape <= OSC_ESCAPE`, the last state before this branch. Evidence: the test failed as soon as the DCS states existed (`assertion failed: g.escape <= OSC_ESCAPE`). Cause: two new states after it. Fix: the bound is DCS_ESCAPE. Proof: the test passes, and it still fails if `escape_byte` leaves any other number there.
2. **Two tests that did not see what they named.** Found by mutation. A DCS cancelled by CAN still answered when CAN was not handled (mutant 5): the cancelled string went on and was answered at the next ST. A `CSI ? N W` with any N, or with more numbers, reset the stops (mutant 6). Fix: a cancelled string followed by `x ESC \` must answer nothing, and `CSI ? 6 W` and `CSI ? 5 ; 1 W` must leave cleared stops cleared. Proof: both mutants fail.

No bug was found in the code.

## Tests

- `cd console && cargo test --release`: 75 pass, 1 ignored. New tests:
  - `a_program_may_ask_a_setting_decrqss`:
    - each setting, before and after it is changed, ended by ST and by BEL;
    - an unknown setting, and one whose bytes would type a command;
    - a string too long, cancelled, another DCS, an empty one;
    - a question split into one-byte writes;
    - nothing of a DCS shown, and an ESC inside one starting a sequence.
  - `the_tab_stops_are_reported_and_set_every_8_again`:
    - the stops at power-on, after TBC and HTS, after DECST8C, with none set;
    - other numbers, markers and final bytes not answered;
    - a 320-column screen's list not answered.
  - `the_alternate_screen_keeps_the_main_screens_origin_mode`: on and off, kept across the alternate screen; RIS forgets it.
- `cd gui && cargo test --release`: 295 pass. New: `a_blinking_cursor_is_shown_half_the_time_from_the_last_key`. It covers the phases, the next change exactly where the phase flips (checked for every tick of five periods), a clock read before the key, and no overflow near u64::MAX.
- Mutants, by hand: 13 tried, 13 caught (two after Bugs 2):
  - a too-long string answered;
  - the shape always 0;
  - the pen with "ESC [" left in;
  - the region from 0;
  - an unknown setting answered "1";
  - CAN not cancelling (2);
  - DECST8C for any N (2);
  - the stops past the screen's width reported;
  - `CSI 2 ; 1 $ w` answered;
  - 1049 not putting origin mode back;
  - an over-long report cut instead of dropped;
  - `blink_next` one period early;
  - the cursor shown only in the first period.
- Fuzz: `FUZZ_JOBS=1 nice tools/fuzz.sh run 300 terminal` (the k270-scrollback-1 target, which writes any bytes, resizes, searches, keeps and adopts): 300 s, cov 7148 (6886 on k274-fold-1), corpus 1371, 0 crashes.
- Warnings:
  - console `cargo clippy --release --all-targets`: none.
  - gui's: none in terminal.rs.
  - user/ `cargo clippy --release --bin term`: the same 16 warnings in term.rs as main, none new.
  - `cargo check --release --target aarch64-unknown-none --bin term`: passes.
- **Not booted.**

## What is still missing

- Left and right margins (DECSLRM, `CSI ? 69 h` and `CSI l ; r s`). Every row operation would need to know the margins, and `CSI s` would become two meanings. It is K269's last named leftover.
- DECRQSS for other settings (DECSCA, DECSLPP and others). They are answered "not known", which is what a program expects of a terminal that does not have them.
- The blink period is fixed at half a second. There is no setting, and no "never blink" for those who find it distracting. A setting such as `terminal.cursor-blink=off` would be the next step (K127's accessibility settings).

## The goals

No change. The answers are made of numbers only, so output cannot type into the shell. A DCS string is bounded (16 bytes kept), and the tab report is bounded by REPLIES_MAX. The blink costs one wake-up per half second, and only while the window has the keys and its program asked for a blinking shape.

## Testing note

Not booted. Boot steps for MaK-WSL:

1. `make run64` (or `make gui64`) and open the terminal.

| Do | You should see |
|---|---|
| `printf '\033[5 q'` | a bar cursor that blinks, half a second on and half off; typing shows it at once |
| Click another window, then back | steady while the other window has the keys, blinking again after |
| `printf '\033[2 q'` | a steady block |
| `printf '\033[5 q\033P$q q\033\\'; cat -v` and Enter, then Ctrl+D | `^[P1$r5 q^[\` typed back, as the answer |
| `printf '\033[2$w'; cat -v` and Enter, then Ctrl+D | `^[P2$u1/9/17/25/...^[\` |
| `printf '\033[3g\033[?5W'; printf 'a\tb\n'` | `b` at column 9: the stops set every 8 again |
| `printf '\033P$qevil\033\\'; cat -v` and Enter | `^[P0$r^[\` only, never `evil` |

Automated: `make gui64-test` and `make boot64-test` (no check of these yet; the console's host tests cover them).
