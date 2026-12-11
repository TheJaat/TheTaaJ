# `exit` closes a pane whose shell opened other panes (term-5)

*MaK-WSL/desktop, 2026-12-10. Stacked on `term-4`. Fixes term-4's bug 4.*

## Why

term-4's gui64-test and aarch64-gui-test found it: in a tab split three ways, `exit` in pane 1 ended pane 1's shell (`[process] 73 "shell" exited with code 0`), but the pane stayed open, and the terminal never heard that the shell had gone. term-4 worked around it in the test by closing the pane with Ctrl+Shift+W, and recorded it as open.

## What it is

When the shell starts a program, it gives it a standard error: until now, always a copy of the shell's own screen (`Self::delegate(self.screen)` in `start`). That is right for a command. It is wrong for a shell that gets a screen of its own, which is what a new pane's or another terminal's shell gets.

The terminal asks the *focused* pane's shell for a new pane. So pane 1's shell (73) started pane 2's shell (74), and gave it a copy of pane 1's screen as standard error. When 73 ended, 74 still held a sending end of pane 1's screen, so the terminal's receiving end never saw PeerClosed.

Now, in `start`:
- a `Grant::Shell` started with an output channel (a pane's or a terminal's shell) gets a copy of *its own* screen as standard error;
- a terminal (`Grant::Terminal`) gets none: it writes no standard error, and logs instead. Given the shell's screen, it would hold it open in the same way;
- every other program still gets the shell's screen, as before.

## Bugs

### 1. A pane shell held the screen of the shell that started it (term-4's bug 4)

- **Evidence.** In term-4's run 3, both gui tests failed the check `the pane's shell's exit did not close it (K271)`. Pane 1's shell exited, and no `pane 1's shell has ended` line followed.
- **Cause.** `start` gave every program `Self::delegate(self.screen)` as standard error, including the shells for new panes. A pane shell started by another pane's shell (the focused one, `panes[focus].shell_keys` in term.rs) thereby kept that pane's screen channel open after its own shell ended. term-3's test only ever ended a pane that had started nothing, so this never showed.
- **Fix.** Standard error chosen by grant, as above, with a comment saying why.
- **Proof (for the night).** gui64-test and aarch64-gui-test, with `exit` in pane 1 again: `pane 1's shell has ended - its pane closes`, then Ctrl+Shift+W closes the last pane (`pane 1 closed`). Both checks are in the test.

## How I checked it

- `make iso64` builds clean for x86_64.
- **Boot tests: for the night** (the user's rule: tests run at night). These were queued and then cancelled before they got the lock:
  - `gui64-test` and `aarch64-gui-test`: the new `exit` in pane 1, then Ctrl+Shift+W;
  - `boot64-test`: `start` is on every program's path;
  - `aarch64-test`.
- The fix is in the evidence's terms: term-4's run 3 shows shell 73 exiting while its pane stays open. With 74 holding its own screen as standard error, nothing of 73's screen is left open.

## Not done

- Asking the *first* pane's shell for every new pane instead would also have avoided this, but it would make every pane a child of one shell. Fixing the handle is the narrower change.

## For the coordinator

- K271 (`docs/items/era-19.md`): a pane's `exit` now closes it whichever shell opened the others; built on `term-5`.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `make iso64` builds clean for x86_64.
- **Boot tests: for the night** (the user's rule: tests run at night). These were queued and then cancelled before they got the lock:
  - `gui64-test` and `aarch64-gui-test`: the new `exit` in pane 1, then Ctrl+Shift+W;
  - `boot64-test`: `start` is on every program's path;
  - `aarch64-test`.
- The fix is in the evidence's terms: term-4's run 3 shows shell 73 exiting while its pane stays open. With 74 holding its own screen as standard error, nothing of 73's screen is left open.
