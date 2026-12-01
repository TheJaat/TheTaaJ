# The desktop lane's last items: not built, and why

*Journal entry #NNN · K45, K125's rest, K127's rest (MaK-WSL/desktop), looked at overnight on 2026-11-30 on MaK-WSL/sched's session (the user's order: build the lanes, nothing merged; K?-boot-console left out by the user, to discuss later). Nothing is built. This entry says what each waits for.*

## K45, job control (process groups, Ctrl+Z, `fg`, `bg`, SIGTSTP/SIGCONT)

**Waits for TheJat-WSL's J57 and J85**, the user's condition of 2026-11-29: "K45 waits until TheJat-WSL's J57 and J85 are merged".
- **J57:** `exec` hands signals and the keyboard on to the program it starts.
- **J85:** termios on the pseudo-terminals.

Job control is built on both: Ctrl+Z is the terminal's (J85's line discipline) turning a key into SIGTSTP for the foreground group, and `fg` hands the keyboard back (J57). On origin/main at `2a13635b` neither is done (their rows: "Entry 100's exec is spawn-and-wait"; "With K44").

## K125's rest (a screen lock; limits on windows)

The first part is done (entry 229: Ctrl+Alt+Delete always reaches the display). What is left:
- **A screen lock:** it needs a password checked against something. That is the `services` lane's account store (K108, users and passwords), not built.
- **Limits on how many windows a program opens:** they need to know which program is which across restarts - the same.

## K127's rest (a screen reader)

The keyboard, high contrast and zoom are done (entry 229). A screen reader needs a voice: Era 11's speech synthesis, which is not built. K47's sound driver (branch `devices-audio`, tonight) is the first step towards it.

## Bugs

None: nothing was built.

## What is still missing

All three, after what each waits for (above).

## Testing note

Nothing to test: nothing was built. This entry only records what K45, K125's rest and K127's rest wait for.

(The entry had no testing note at first. The night test of 2026-12-01 passed it, and then merge-item stopped: `tools/testing-notes.py` takes every entry's "Testing note", and found none here.)
