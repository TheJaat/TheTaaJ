# The gui test waits for what comes after its keys, not for what came before (focus-check-1)

*MaK-WSL/desktop, 2026-12-10. Stacked on `term-5`. The coordinator asked for it: the K116 check failed on three branches, each time passing on a rerun.*

## Why

gui-test's check "counter was told Enter came up, but its down went to the terminal (K116)" failed on three branches, each passing when run again:
- `desktop-3`'s first gui64-test, which its journal records as its bug 2;
- `gl-2`'s first aarch64-gui-test, recorded in gl-2's journal under How I checked it;
- `term-4`'s run 3, aarch64-gui-test.

A check that fails one run in a few costs a merge night a rerun each time.

## What it is

- **`next:TEXT`**, a new token for both key senders: `qemu-boot.sh` (x86_64) and `qmp-type.py` (AArch64). It waits, ten seconds at most, until TEXT is in the log *after the last key, button or monitor command was sent*. The senders record the log's size just before sending each one.
- **gui-test** uses `next:` for its four waits on text that an earlier step had already printed:
  - `[counter] window` after the panel's click;
  - `[counter] window` after `counter attention 2 &`;
  - `[counter] has the focus` after the last `counter &`;
  - `focus: window 1` after each Alt+Tab.
- **The K116 check counts**: it fails only if counter was told of more Enter ups than downs. Before, it failed on any Enter up at all, so it also fired when the keys meant for the terminal reached counter whole, downs and ups, as they did here.

## Bugs

### 1. `see:` waits did not wait for text an earlier step had printed

- **Evidence.** term-4's run 3, `build/aarch64/gui.log`:
  - `[shell] line: "counter &"`, then `[display] key for the window manager: Cycle` (the Alt+Tab), *then* `[display] window 6 "counter" opened` and `[display] focus: window 6 "counter"`;
  - after that, every key of `display crash` went to counter: `[counter] key d`, `key i`, ... `key code 28 down`, `key code 28 up`.
  
  desktop-3's journal (its bug 2) describes the same thing: counter got `d`, `i`, `s`, `p`, and the display never crashed. gl-2's first aarch64-gui-test failed at the same check, "before any gl program".
- **Cause.** The test's own timing, not the compositor: the display behaved correctly throughout. `see:TEXT` returns as soon as TEXT is *anywhere* in the log (`grep -aqF` in qemu-boot.sh; `count(log, want) > 0` in qmp-type.py). Two waits were met at once by older lines:
  - `see:[counter],window` matched `[counter] window 5 open` from an earlier counter;
  - `see:focus:,window,1` matched an earlier `focus: window 1 "terminal"`.
  
  So the Alt+Tab went out before the new counter's window existed. It cycled the focus among the old windows, and then the new window opened and took the focus as new windows do. desktop-3's fix (Alt+Tab, then wait for `focus: window 1`) had the same flaw, so it held only when the counter opened quickly. Hence passes on rerun, more often failing under AArch64's emulation, where the window opens later.
- **Fix.** `next:` as above. The four waits that can be met by older text now wait for new text.
- **Proof (for the night).** gui64-test and aarch64-gui-test, 5 runs each, under the lock.

### 2. The K116 check took any Enter up as the fault it looks for

- **Evidence.** In the run above, counter was told `key code 28 down` *and* `key code 28 up`: a whole Enter, both halves its own. That is not "its down went to the terminal", but the check (`grep -aq 'key code 28 up'`) failed on it and named the wrong fault.
- **Fix.** Count both, and fail only on more ups than downs. Its comment says why.
- **Proof (for the night).** The same runs.

## How I checked it

- The cause was read from the code (`qemu-boot.sh`'s and `qmp-type.py`'s `see:`) and from the logs: term-4's `build/aarch64/gui.log`, desktop-3's journal bug 2 and gl-2's journal.
- `bash -n` on qemu-boot.sh and gui-test.sh, and `py_compile` on qmp-type.py: clean.
- `next:`'s look past an offset, checked by hand: `tail -c +$((mark + 1))` on a file that holds the text only before `mark` finds nothing; text appended after it is found.
- **Boot tests: for the night** (the user's rule: tests run at night):
  - `gui64-test` 5 times and `aarch64-gui-test` 5 times, on this branch's top;
  - `edit64-test` and `aarch64-edit-test` once each (edit-test's three waits);
  - `boot64-test` and `aarch64-test` once each (the Makefile's `TERMINAL_KEYS`, `serial-type.py`, `typed_line.py`);
  - every run must pass. Any `qmp-type: never saw ... after the last key` or `qemu-boot: never saw ... after the last key` line in the logs is a wait that timed out, and is to be looked at even when the run passes.

## The audit of every `see:` (asked by the coordinator)

**Method.** For each test script and the Makefile's key lists, I took the `see:` waits in order and checked them against a real log of that test (`build/gui64.log`, `aarch64/gui.log`, `edit64.log`, `aarch64/edit.log`, `screen64.log`, `aarch64/screen.log`, `languages64.log`, `speech64.log`, `trace64.log`, `crash64.log`, `serial64.log`). A wait is *stale-matchable* if its text is already in the log before the point where the previous wait was met: it then returns at once, before the key it follows has done anything. The script is `see-order.py`, in Track B's scratch, not committed. 228 waits were checked; 48 of their texts were in no log I had (tests not run in this tree), and those were read by hand.

**Switched to `next:`**, each directly after the key it waits on:
- gui-test:
  - `key code 42 up` after Shift (Shift+= printed one before);
  - both `wheel` waits (the second matched the first);
  - `window 2 resized` after the grip's drag (the maximise and restore printed it);
  - `focus: window 1` and `closed by its close box` after the panel's counter (an earlier counter printed both);
  - `menu opened` and `menu closed` after Ctrl+Esc (the panel's click printed them);
  - `[counter] window` (×2);
  - `[counter] has the focus`;
  - `window 1: high contrast on/off`;
  - `[shell] a new pane`;
  - `tab 1 of 2`, `tab 2 of 2` and `pane 2 opened`;
  - `pane below this one` and `pane 3 opened`;
  - `window 1: light theme on/off`;
  - `focus: window 6` and `[counter] key +`.
- edit-test:
  - `asked again` after the second click (the first Ctrl+Q asked);
  - `to line 3` after Shift+End (`went to a line` printed one);
  - `menu bar opened`, which now directly follows F10 (it was after Esc, and matched the first F10's line).
- Makefile `TERMINAL_KEYS` (boot64, both architectures): `tab 2 of 2` after Ctrl+PgDn. "pane 1 opened, ... in tab 2 of 2" printed it first, so the Ctrl+Shift+W after it could come before the switch.

**Left as `see:`, with the reason:**
- **The first time its text appears**, so no older line can match: every other wait in gui, edit, screen, languages, speech, trace and crash, and the Makefile's other key lists. For example, `[counter] window` for the first counter, `the file service is there`, `adopted`, `reading 3 keys` (each once in serial64.log), and `[shell] ready` at each test's start (the log is new).
- **A new log of its own**: screen-test's second boot (`see:[display],pointer,acceleration,0`, `see:left,button`). Its log is new, so the first boot's lines are not in it.
- **"Has appeared at some point" checks** (`said`, `grep`): not waits, and unchanged.
- **`see~~:` waits** (languages, speech, stall) are on text said once.

**Senders.** `next:` is in all three: `qemu-boot.sh` (x86_64 boots), `qmp-type.py` (AArch64 gui, edit and screen tests) and `serial-type.py` (AArch64 serial boots). `typed_line.py` skips it when working out each Enter's line.

**Found on the way, not changed.** `typed_line.py` skips `see:` but not `see~~:`, so a line with a `see~~:` wait is taken as "not plain text", and its Enter waits for any `[shell] ran` instead of its own. That is harmless as it is, and changing it would change what those tests wait for. It is noted here for the next test branch.

## Not done

- `see:` itself is not changed to look only after the last key: many waits rely on text printed while earlier keys were still being typed (a line's output, then a wait), so that change would need every test run again.

## For the coordinator

- No work item. K116's check made sound; the flake desktop-3, gl-2 and term-4 each met is fixed. The merge night can take this branch before any branch that runs gui-test.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- The cause was read from the code (`qemu-boot.sh`'s and `qmp-type.py`'s `see:`) and from the logs: term-4's `build/aarch64/gui.log`, desktop-3's journal bug 2 and gl-2's journal.
- `bash -n` on qemu-boot.sh and gui-test.sh, and `py_compile` on qmp-type.py: clean.
- `next:`'s look past an offset, checked by hand: `tail -c +$((mark + 1))` on a file that holds the text only before `mark` finds nothing; text appended after it is found.
- **Boot tests: for the night** (the user's rule: tests run at night):
  - `gui64-test` 5 times and `aarch64-gui-test` 5 times, on this branch's top;
  - `edit64-test` and `aarch64-edit-test` once each (edit-test's three waits);
  - `boot64-test` and `aarch64-test` once each (the Makefile's `TERMINAL_KEYS`, `serial-type.py`, `typed_line.py`);
  - every run must pass. Any `qmp-type: never saw ... after the last key` or `qemu-boot: never saw ... after the last key` line in the logs is a wait that timed out, and is to be looked at even when the run passes.
