# Bracketed paste at the shell's prompt (term-16)

*MaK-WSL/desktop (Track B), 2026-12-11, in the night of development only (the user: no night test). The coordinator's item, from Track F: desktop-14's "Left for Track B". Stacked on `edit-3` (by merge, never rebased). It changes:*
- *the ABI (`abi::display::MODE_PASTE`, TheKernel) and gui-test (TheKernel);*
- *the line discipline (`input`), `term`, `lineedit` and the shell;*
- *`docs/terminal.md`.*

*Searched first: term-6 already had DECSET 2004, and term wrapped a paste when a program asked for it, but nothing at the prompt asked. The shell's line editor took every pasted newline as Enter.*

## Why

Copied text with a newline in it, pasted at the prompt, ran line by line: the second line ran as soon as it arrived. Drops are pastes (desktop-14's `gui::drag::as_paste`), so a dragged name went the same way. desktop-14 refuses names with control characters, but copied text has no such check.

## What it is

- **The shell asks by the mode, not with an escape.** While it edits a line, the shell's mode is `MODE_SIGNALS | MODE_PASTE`. `MODE_PASTE` is a new bit (8) in `abi::display`, MODE's message. `ESC [ ? 2004 h` on the screen would be shown as text by a serial console and land in the boot tests' logs. Colours are off by default for the same reason. `run_typed` puts `MODE_DEFAULT` back before anything runs, so a program never gets brackets it did not ask for. The serial port's driver and the discipline ignore the bit wherever there is no paste.
- **The marks go through the line discipline** (`Discipline::paste_bracketed`). Outside the canonical mode, the discipline keeps keys until the reader's next READ.
  - term-6 sent `ESC [ 200 ~` and `ESC [ 201 ~` past it. The end could therefore overtake pasted keys still kept, and the reader would take the rest of the paste as typed. That was a term-6 bug for any raw reader (Bugs, 1).
  - Now both marks are keys of their own, kept in order. In the canonical mode nothing changes: the marks go round the discipline, as term-6 sent them.
- **A cut paste is said, and needs a second Enter** (the coordinator's rule: a path cut short is another path). A paste can be cut two ways: the terminal's kept keys (4 KiB) or the line's own room (`LINE_MAX`, 256 bytes).
  - In the first case the discipline ends it with `ESC [ 202 ~` (`PASTE_END_CUT`, TheTaaJ's own) instead of `ESC [ 201 ~`. Only a reader that asked by MODE_PASTE gets it; a DECSET 2004 reader gets the end it knows.
  - lineedit then writes on a row of its own `[the paste was cut short: look at the line - Enter, then Enter again, runs it]`, once, with the prompt and the line again under it. After a long line there would be no room for the note.
  - The first Enter only writes `[Enter again runs the line as shown]`; the second runs it. A new line, or Ctrl+C, drops the state.
- **The end always arrives.** If a paste fills the keys kept (4 KiB), its last characters are dropped to make room for the end; drops are counted and logged as before. A reader left waiting for the end would take every later Enter as pasted.
- **A paste cannot end itself early.** The discipline's `paste` drops every control code but the line's end, ESC included (K120), so `ESC [ 201 ~` inside the text reaches the reader as `[201~`. That is now host-tested. lineedit also takes only `ESC [ 201 ~` as the end, and while pasting:
  - every other escape and control code does nothing (no Ctrl+U emptying the line, no arrows);
  - its line ends (`\r\n` as one) and tabs are text (`Key::Pasted`).
- **Pasted text goes in the line.** Line ends and tabs show as `↵` and `⇥`, one cell each: written out, they would move the cursor and the editor would lose its place. They can be edited like the rest. **Enter runs the whole text**, as the language reads a script.
  - A line of several is kept for Up in the session, but not written to `.sh_history`, which keeps a line each. load_history already left out lines with control characters.
  - `begin` ends a paste whose end never came, so a new line's Enter is always Enter. Ctrl+C (`cancel`) does the same.
- **term** brackets a paste if the screen asked (DECSET 2004, term-6) or the mode did (`pastes_bracketed`: MODE_PASTE outside the canonical mode). Drops are pastes in term, so they are covered too. The wait for a full queue is now `abi::TICKS_PER_SECOND`, not a literal 100.

## Bugs

1. **The end of a bracketed paste could overtake the paste** (term-6's, found by reading while building this).
   - **Evidence:** `Discipline::key` keeps every key while the reader is not waiting, and gives them one per READ. term sent the end mark with `taaj::send`, past the discipline. With a raw reader, the first pasted key went out at once and the rest were kept, while the end mark was already in the channel.
   - **Cause:** two paths to one channel.
   - **Fix:** `paste_bracketed`, with the marks as kept keys.
   - **Proof:** `a_bracketed_paste_keeps_its_marks_in_order_and_always_ends` reads it back READ by READ: `ESC[200~ls\nx ESC[201~` in order. A paste three times the keys kept still ends with the end mark, and the drop is counted.
2. **The test's own count was wrong once:** I expected the cursor at cell 20, but the row has 19 cells. I fixed the test, not the code.

## How I checked it

- `cargo test` in `input/`: 96 (2 new):
  - `a_paste_cannot_end_its_own_brackets`: `safe ESC[201~ \n rm -rf x ESC[200~` pasted gives no ESC at all, just `safe[201~\nrm -rf x[200~`. MODE_PASTE counts only outside the canonical mode.
  - `a_bracketed_paste_keeps_its_marks_in_order_and_always_ends`: as in Bugs 1. The cut paste ends with `ESC[202~` under MODE_PASTE and with `ESC[201~` without it (DECSET 2004's reader); the canonical mode has no marks, lines as before.
- `cargo test` in `lineedit/`: 47 (3 new) and 62 with sh:
  - `a_bracketed_paste_is_put_in_the_line_and_not_run`: `echo ` then a paste of `one\r\ntwo\tthree\n`. Nothing is run; the line is `echo one\ntwo\tthree\n`, shown `echo one↵two⇥three↵` with the cursor at cell 19. Backspace and Enter run `echo one\ntwo\tthree`, which is in the session's history but not in `to_save`. After it, Enter is Enter.
  - `a_cut_paste_is_said_and_needs_a_second_enter`:
    - `rm ` + a paste ended by `ESC[202~`: the note is on the screen and the line is drawn again under it; the first Enter runs nothing and says so; the second runs `rm /tmp/a-long-na`; the next line takes one Enter;
    - a paste of LINE_MAX + 50 bytes: the line is LINE_MAX, the note appears once, and two Enters are needed;
    - a whole paste takes one Enter; Ctrl+C drops the note.
  - `a_paste_cannot_act_as_keys`: Ctrl+U, Left, Alt+B and Ctrl+C inside a paste do nothing (`keep abcde`). A paste with no end is ended by Ctrl+C and the next `begin`. An end with no start is nothing.
- `shell`, `term` and `serial` build for x86_64, and shell and term for AArch64.
- Boot check added to `gui-test.sh` (TheKernel): the existing paste at the prompt (`echo ` + Ctrl+Shift+V, K41) must now log `[term] window 1: the paste bracketed`, which shows the shell's MODE_PASTE reached term. `[shell] line: "echo clicks: 2"` still holds.
- **Boot tests: for the night:** `gui64-test` (and `aarch64-gui-test`), `boot64-test` (the serial console takes the new bit).

## Not done

- A boot test pasting text with a newline at the prompt: the clipboard would need two rows selected in term. The decoding and the order are host-tested.
- Line ends and tabs in pastes to programs in the canonical mode (`cat`) are lines, as before. A program that wants to tell pasted from typed asks with DECSET 2004.

## For Track F (desktop-14's "Left for Track B")

- Done here: Ctrl+Shift+V and drops at the shell's prompt are bracketed and put in the line, not run. desktop-14's refusal of control characters in drags stays, a second wall for names. The coordinator relays this.

## For the coordinator

- Merge after `edit-3`. TheKernel's commit (abi MODE_PASTE, gui-test) first.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `input/`: 96 (2 new):
  - `a_paste_cannot_end_its_own_brackets`: `safe ESC[201~ \n rm -rf x ESC[200~` pasted gives no ESC at all, just `safe[201~\nrm -rf x[200~`. MODE_PASTE counts only outside the canonical mode.
  - `a_bracketed_paste_keeps_its_marks_in_order_and_always_ends`: as in Bugs 1. The cut paste ends with `ESC[202~` under MODE_PASTE and with `ESC[201~` without it (DECSET 2004's reader); the canonical mode has no marks, lines as before.
- `cargo test` in `lineedit/`: 47 (3 new) and 62 with sh:
  - `a_bracketed_paste_is_put_in_the_line_and_not_run`: `echo ` then a paste of `one\r\ntwo\tthree\n`. Nothing is run; the line is `echo one\ntwo\tthree\n`, shown `echo one↵two⇥three↵` with the cursor at cell 19. Backspace and Enter run `echo one\ntwo\tthree`, which is in the session's history but not in `to_save`. After it, Enter is Enter.
  - `a_cut_paste_is_said_and_needs_a_second_enter`:
    - `rm ` + a paste ended by `ESC[202~`: the note is on the screen and the line is drawn again under it; the first Enter runs nothing and says so; the second runs `rm /tmp/a-long-na`; the next line takes one Enter;
    - a paste of LINE_MAX + 50 bytes: the line is LINE_MAX, the note appears once, and two Enters are needed;
    - a whole paste takes one Enter; Ctrl+C drops the note.
  - `a_paste_cannot_act_as_keys`: Ctrl+U, Left, Alt+B and Ctrl+C inside a paste do nothing (`keep abcde`). A paste with no end is ended by Ctrl+C and the next `begin`. An end with no start is nothing.
- `shell`, `term` and `serial` build for x86_64, and shell and term for AArch64.
- Boot check added to `gui-test.sh` (TheKernel): the existing paste at the prompt (`echo ` + Ctrl+Shift+V, K41) must now log `[term] window 1: the paste bracketed`, which shows the shell's MODE_PASTE reached term. `[shell] line: "echo clicks: 2"` still holds.
- **Boot tests: for the night:** `gui64-test` (and `aarch64-gui-test`), `boot64-test` (the serial console takes the new bit).
