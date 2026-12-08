# Moving by words at the shell's prompt (word-move)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-08. The user's request (2026-12-08): "yes, add word movement", after asking whether the terminal's Left and Right move the cursor. Since shell-1 (J83, entry 339) they move one character at a time; whole words could not be skipped.*

## What was missing

- **The shell's line editor (`lineedit`) had no word movement.** bash's Ctrl+Left and Ctrl+Right, and Alt+B and Alt+F, were missing. A long path could only be crossed one character at a time. Ctrl+W already deleted the word before the cursor.
- **The keyboard sent nothing it could have used.** `input::terminal_bytes` dropped the modifiers on the arrows, so Ctrl+Left came as plain Left (`ESC [ D`). It knew nothing of Alt: Alt+B was a plain "b".

## What was done

**The keyboard** (`input/src/lib.rs`, `terminal_bytes`). It now sends, as xterm does:
- **Ctrl or Alt with an arrow, Home or End:** `ESC [ 1 ; m` and the key's letter. m is 1, plus 2 for Alt, plus 4 for Ctrl. Ctrl+Left is `ESC [ 1 ; 5 D`.
- **Alt with a letter or digit:** ESC, then the character (xterm's "meta sends escape"). Alt+B is `ESC b`.
- **Unchanged:**
  - Ctrl with a letter is still its control code, also with Alt;
  - Shift with an arrow is still the arrow;
  - Alt with anything else is the character;
  - Delete and the other `~` keys are as before.

`TerminalBytes` holds 8 bytes, not 4: the new sequences are 6. `Decoder::alt_held` is new. All four callers pass it:
- the PS/2 driver `kbd`;
- `hid` (virtio);
- `usbhid`;
- the display's `input::keyboard`, which makes the terminal's bytes since K116.

**The line editor** (`lineedit/src/lib.rs`):

| Keys | What they do |
|---|---|
| Ctrl+Left, Alt+B, Alt+Left | to the start of the word before the cursor |
| Ctrl+Right, Alt+F, Alt+Right | to the end of the word after it |

- **A word is letters and digits, as in bash (readline).** `/usr/bin/file.txt` is four words, and the cursor stops inside a path. Ctrl+W still deletes back to a blank, as bash's does.
- **The decoder keeps the modifier of `ESC [ n ; m`.** Before, it dropped the first number at the `;`. Now Ctrl+Delete (`ESC [ 3 ; 5 ~`) is Delete. Before, that sequence came to nothing.
- **Escape then `b` or `f` moves too**, as in bash, where ESC is the Meta prefix. Escape followed by any other key is that key, as before.

**The desktop programs' decoder** (`gui/src/text.rs`, `Keys`, used by `edit`, `calc`, `fileman` and `view`) ended an `ESC [` sequence at the first byte that was not a digit. Ctrl+Left would have typed "5D" into the text. It now reads past the `;`, and Ctrl+Left is Left there, as it was. Word movement in the desktop editor is not part of this step.

**The terminal's line discipline** (`input/src/discipline.rs`) needed nothing. A program reading whole lines gets keys whole, and an escape key does nothing there, as before.

**The typing scripts** (`typed_line.py`, used by `serial-type.py` for the AArch64 boots) know `ctrl-left`, `ctrl-right`, `alt-b` and `alt-f`. A `ctrl-` name in its table is not taken for Ctrl+C's "the line is abandoned". QEMU's QMP has the keys by name (`ctrl`, `alt`, `left`), so `qemu-boot.sh` and `qmp-type.py` needed nothing.

## How it was checked

- **Host tests:**
  - `lineedit`: 18, with the new `ctrl_and_alt_with_the_arrows_move_by_words`. It covers both keys of each pair, both ends of the line, Shift with an arrow, Ctrl+Delete, ESC and another letter, and a sequence arriving in three pieces as the serial port sends it.
  - `input`: 79, with `ctrl_and_alt_with_arrows_and_letters` and `the_decoder_knows_alt`.
  - `gui`: 133, with the modifier sequences read as their keys.
- **The boot test (`EDIT_KEYS`, typed by `boot64-test` and the boots that type the same keys):** `echo wm b d`, then Ctrl+Left, Alt+B, `a`, Ctrl+Right, `c`, Alt+F, `e`, then Enter. The shell must say `wm abc de` (`EXPECT_EDIT`). Each key is pressed in QEMU, so the whole path is checked: the keyboard's driver, the display, the terminal, then the shell's editor.

## Bugs

None found yet.

## Testing note

- `make kernel64-test` runs the host tests of `lineedit`, `input` and `gui`.
- `boot64-test` and the AArch64 boots type the word movement line: "wm abc de" is expected in the log.
