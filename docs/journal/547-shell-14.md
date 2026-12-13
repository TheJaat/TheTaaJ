# Why a line is wrong, shown before Enter (shell-14)

*MaK-WSL/desktop (Track B), 2026-12-10. From shell-12's "Not done". Stacked on `shell-13` (by merge, never rebased). It changes `lineedit` (the checker's answer, the hint after the line), `shell.rs`'s checker, the Makefile's boot expectations and `docs/using-taaj.md`. Earlier work looked for first (`git log --all -S first_error`, the K268 commits): only shell-5 and shell-12, which this builds on.*

## Why

shell-12 marks where a line goes wrong, on red, but not why. The reason (`syntax error: '|' where a command should be`) came only after Enter, and fish shows it as you type.

## What it is

- **`lineedit::Checker`** (a type): for a line, where it goes wrong (a byte) and why. The editor keeps both for the last line asked about (`error_of`), so a line is still parsed once, as in shell-12.
- **The reason after the line**, greyed (SGR 90, as the history's suggestion), after two blanks:
  - only with highlighting on and the cursor at the line's end;
  - only when there is no history suggestion (the suggestion is something to take, the reason is not);
  - cut to the row, and control characters dropped;
  - Right never takes it (it is not the suggestion);
  - gone when the cursor moves back, when the line is mended, and at Enter (which shows the line as typed, as for the suggestion).
- **The shell's checker** gives sh-1's own message, `Refused::describe()`, the very text Enter prints. It is parsed again only for a wrong line, and only once a line (the editor's cache). It is still `sh::parse` alone: nothing expanded or run (shell-12's condition).

## Bugs

None found.

## How I checked it

- `lineedit`'s host tests: 43 in the library (1 new) and 62 in `tests/with_sh.rs` (1 new):
  - `why_the_line_is_wrong_is_greyed_after_it`:
    - `ls | |` shows `  syntax error: '|' where a command should be` after it, grey, with the cursor at the line's end;
    - Right takes nothing;
    - moving back hides it, and mending the line hides it;
    - on a 20-column grid it is cut to the row.
  - `the_reason_is_sh_s_own`: sh-1 says `syntax error: '|' where a command should be` for `echo a | | x`.
  - shell-12's tests updated for the reason after the line.
- The shell builds for x86_64.
- Boot expectations (`EXPECT_SH1`, in `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`): after shell-12's `echo a | | x`, the log must hold `syntax error: '|' where a command should be`. The line is dropped with Ctrl+U, not run, so that text can only be the hint's.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`.

## For the coordinator

- Merge after `shell-13`.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `lineedit`'s host tests: 43 in the library (1 new) and 62 in `tests/with_sh.rs` (1 new):
  - `why_the_line_is_wrong_is_greyed_after_it`:
    - `ls | |` shows `  syntax error: '|' where a command should be` after it, grey, with the cursor at the line's end;
    - Right takes nothing;
    - moving back hides it, and mending the line hides it;
    - on a 20-column grid it is cut to the row.
  - `the_reason_is_sh_s_own`: sh-1 says `syntax error: '|' where a command should be` for `echo a | | x`.
  - shell-12's tests updated for the reason after the line.
- The shell builds for x86_64.
- Boot expectations (`EXPECT_SH1`, in `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`): after shell-12's `echo a | | x`, the log must hold `syntax error: '|' where a command should be`. The line is dropped with Ctrl+U, not run, so that text can only be the hint's.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`.
