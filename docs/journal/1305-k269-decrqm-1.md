# k269-decrqm-1 (M8, K269): a program may ask a mode's state (DECRQM)

*Journal entry · TheJat-WSL, 2026-12-24. On k217-displayid-1. TheTaaJ: console (`mode_state`, `report_mode`, the parser's `$ p`, a test), K269's row. No kernel change. K269's row left DECRQM after k269-margins-1.*

## Why

Before a program uses a mode, it can ask the terminal whether it knows the mode and whether it is set: DECRQM, `CSI ? Ps $ p` for a DEC private mode and `CSI Ps $ p` for an ANSI one. The answer is DECRPM, `CSI ? Ps ; Pm $ y`. Programs that ask include:
- vim (bracketed paste, the cursor keys);
- notcurses and other newer libraries (synchronized output, 2026; the mouse modes);
- vttest's "report modes" screen.

TheTaaJ's terminal answered nothing, so a program that asks before it uses a mode waited for a reply that never came, or took the mode as unknown.

## What changed

- **The parser:** a sequence with the intermediate `$` and the final `p`, with no marker or with `?`, now asks for the first number's state. Another marker (`>`), another intermediate, or another final byte asks nothing. Like DECRQSS and DECTABSR (k269-reports-1), the answer goes to the replies queue.
- **`Grid::mode_state(mode, private)`:** 1 set, 2 reset, 3 set for good, 4 reset for good, 0 not known.
  - **Private modes**, every one `private_mode` changes, answered from the same bits:
    - 1 (cursor keys), 6 (origin), 7 (wrap: set unless NO_WRAP), 25 (cursor shown: set unless HIDDEN);
    - 47/1047/1049 (the alternate screen, all three alike), 69 (left/right margins);
    - 1000/1002/1003 (one mouse tracking mode at a time, as `private_mode` keeps them: 1000 is presses alone, 1002 presses and drags, 1003 motion);
    - 1004 (focus), 1006 (SGR mouse), 2004 (bracketed paste).
    - 1048 (saving the cursor) is an action, not a state. It always answers reset, as xterm does when nothing is saved.
  - **ANSI modes:** 4 (insert) follows `h`/`l`. Those the terminal never changes are answered with what it always does: 2 (keyboard action) reset for good, since the keyboard is never locked; 12 (send/receive) set for good, since it never echoes typed text itself; 20 (new line) reset for good, since a line feed never returns the carriage.
  - Everything else is 0, including 2026 (synchronized output) and 5 (reverse video), which this terminal does not do.
- **`report_mode`:** writes `CSI [?] Ps ; Pm $ y` into a 32-byte buffer. The mode number is at most 65535 (the parser's cap) and the state one digit, so it always fits. No 16 KiB buffer.

## Bugs

None in the code. Two of my test's expectations were wrong at first, and the code was right both times:
- a mode number of 4294967295 is answered as 65535, because the parser caps numbers there;
- I asked about 25 after the loop had reset it.

## Tests

- `cd console && cargo test --release`: 83 pass, 1 ignored (82 before). New: `a_program_may_ask_a_modes_state_decrqm`, covering:
  - every private mode at power-on;
  - each one set, then reset;
  - the three alternate-screen names together;
  - the mouse modes replacing each other;
  - unknown modes (2026, 5, 0, a huge number);
  - the ANSI modes, and 7 asked as an ANSI mode (unknown);
  - only the first number answered;
  - five near misses that ask nothing (`>`, `!`, `$ q`, no intermediate, cancelled);
  - the sequence split a byte at a time between text, which shows nothing and goes on.
- Hand mutants of `mode_state` (MaK-WSL, 2026-12-24, on m8-1): nine, eight caught:
  - 7 and 25 answered from the bit, not its inverse;
  - 1000 answered for any press bit;
  - SRM (12) said as changeable;
  - 1048 said unknown;
  - 47 left out of the alternate-screen names;
  - IRM (4) unknown;
  - unknown modes said reset.
- **The one not caught is equivalent:** 1002 answered from `MOUSE_DRAG` alone. `private_mode` leaves only four tracking states (none; press; press and drag; motion alone, 1003), and in each one "the drag bit is set" and "press and drag exactly" agree. No test can tell them apart, so none was added. The exact comparison stays: it is right however `private_mode` changes.
- The x86-64 and AArch64 user checks pass, and console's clippy (all targets) is clean, on m8-1 (MaK-WSL).
- **Not booted** (no QEMU tonight).

## What is still missing

- **`smglr` in a terminfo entry:** there is none in the repo. TheTaaJ's terminal says TERM=xterm-256color, and no terminfo source or tmux configuration is kept here. A user's tmux uses DECSLRM when told the terminal has margins: `set -as terminal-features ',xterm-256color:margins'`. The task asked for `smglr` only if an entry exists, so nothing was added. A TheTaaJ terminfo entry of its own (`taaj`, from xterm-256color plus `smglr`, and `Sync` once 2026 is done) is a change for the user to decide on, because TERM's name is seen by every program that runs.
- The modes not done stay unknown: 2026 (synchronized output), 5 (reverse video), 12 (blinking cursor), 1005/1015 (other mouse forms).
- DECBI/DECFI and DECIC/DECDC (K269's row).

## The goals

A program that asks about a mode gets a true answer: set or reset as the screen has it now, for good when this terminal never changes it, unknown when it does not do it. It never gets silence, and never a mode claimed that the terminal does not do.

## Testing note

Boot steps for MaK (x86_64): `make run64`, then in the terminal:
1. `printf '\e[?2004$p'; cat -v`. `cat -v` shows the reply as typed text: `^[[?2004;1$y` while the line editor has bracketed paste on, or 2 if not. Ctrl-C ends it.
2. `printf '\e[?25$p'; cat -v` gives `^[[?25;1$y`.
3. `printf '\e[?2026$p'; cat -v` gives `^[[?2026;0$y` (not known).

Automated: `cd console && cargo test --release`.
