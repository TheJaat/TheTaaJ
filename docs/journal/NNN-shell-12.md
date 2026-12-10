# Syntax errors marked as the line is typed (shell-12)

*MaK-WSL/desktop (Track B), 2026-12-10. K268's last part ("errors"), from shell-10's "Not done". Stacked on `term-12` (the stack's tip; by merge, never rebased). It changes `lineedit` (a `syntax` module, the editor's checker), `shell.rs`, the Makefile's boot keys and `docs/using-taaj.md`. sh-1's `libc/src/sh.rs` is TheJat-WSL's: it is called, and read by a test, but not changed.*

## Why

K268 asks for a line highlighted as typed: "known or not, strings, errors". shell-5 and shell-10 did the first two. Until now a mistake such as `echo a | | wc`, or a `fi` with no `if`, showed only after Enter, as `syntax error: ...`.

## What it is

- **`lineedit::syntax`**:
  - `Verdict`: right, unfinished or wrong.
  - `ends_too_soon(message)`: sh-1's messages that mean "more lines would finish it". This is the shell's PS2 rule, moved here so that PS2 and the highlighting share one copy.
  - **`first_error(line, verdict)`**: where a wrong line goes wrong. It binary-searches the line's word boundaries (before a blank, after an operator, the end) for the first beginning that is wrong, then takes that beginning's last word or operator.
- **The editor**:
  - `set_checker`: the shell's hook. With highlighting on, the word it names is drawn on red (SGR 41, unlike a missing command's red letters), over any other colour.
  - The last line checked and its answer are kept, so a redraw or a cursor move parses nothing.
- **The shell**:
  - `syntax_verdict(text)`: a trailing `\` or `ends_too_soon` is unfinished, any other `Refused::Syntax` is wrong, and the rest is right. `unfinished` (PS2) uses it.
  - At each prompt with `HIGHLIGHT` on, the checker reads the line after what PS2 continues, so `fi` on its own line after `if true` is right.

### The coordinator's two conditions

1. **The checker only parses.** It calls `sh::parse(text)` and nothing else. I read `libc/src/sh.rs` for this:
   - `parse` is `parse_with(script, &[])`: a `Lexer` over the characters and a `Parser` over the tokens, holding the characters, the tokens, the here-documents and the (empty) aliases.
   - Neither is given the `System` trait. `System` is how sh-1 touches anything outside itself: files, programs, variables, globs (sh.rs's own header says so).
   - sh.rs has no `static mut` and no global state.

   So `parse` expands nothing, runs no `$(...)` or backquote, reads no file and touches no variable. A test proves it on a line holding `$(touch DIR/a)` and `` `touch DIR/b` `` (`the_shells_own_errors_are_found_where_they_are`): the directory stays empty.
2. **Its cost is bounded**:
   - Nothing is parsed in a line over `CHECK_MAX` (2048) bytes.
   - A right or unfinished line costs one parse.
   - A wrong one costs one parse plus a binary search: at most 2 + log2(words) parses.
   - The same line is never parsed twice in a row.
   - Measured in `a_long_line_costs_little` on a 2041-byte line, wrong at its end (the worst case per key): **11 parses, 4.5 ms in a release build and 34 ms in a debug build** on this host (MaK-WSL). An 80-column line costs a small fraction of that.

## Bugs

None found.

## How I checked it

- `lineedit`'s host tests: 40 in the library (4 new) and 4 in the new `tests/with_sh.rs`. That file runs `first_error` with sh-1's own parser: `libc/src/sh.rs` read by `#[path]`, unchanged, as `make libc-test` builds it on its own. sh.rs's own 56 tests run there as well.
  - `the_word_where_it_goes_wrong` and `its_cost_is_bounded`, with a small made-up language: the word found, operators, bytes not characters; at most 12 verdicts for 400 words, 1 for a right line, 0 for one over `CHECK_MAX`.
  - `what_ends_too_soon`.
  - `a_syntax_error_is_shown_on_red_and_checked_once_a_line`, through `console::Grid`:
    - the second `|` of `ls | | wc` is on red, and the first is not;
    - moving the cursor asks the checker nothing;
    - mended, nothing is red.
  - `the_shells_own_errors_are_found_where_they_are`:
    - `echo a | | wc` gives the second `|`;
    - `echo a; fi; echo b` gives `fi`;
    - `ls )` gives `)`;
    - `echo >` gives `>`;
    - `if true` and `echo 'open` are unfinished, not errors;
    - nothing is run (the empty directory above).
  - `a_long_line_costs_little`: the measure above.
  - `what_the_boot_test_looks_for`: typed key by key, the second `|` is sent as `ESC[41m|`.
- The shell builds for x86_64.
- Boot keys (`SH1_KEYS`, with shell-10's `HIGHLIGHT=1`, in `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`): `echo a | | x` is typed, then dropped with Ctrl+U. The log must hold `41m|`.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`.

## Not done

- **The error's reason shown before Enter**: only the place is marked. Enter still says `syntax error: ...` as before.

## For the coordinator

- K268 is now built in full.
- `lineedit/tests/with_sh.rs` reads TheJat-WSL's `sh.rs` as a module. It holds as long as sh.rs stays buildable on its own, as `make libc-test` already needs.
- Merge after `term-12`.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `lineedit`'s host tests: 40 in the library (4 new) and 4 in the new `tests/with_sh.rs`. That file runs `first_error` with sh-1's own parser: `libc/src/sh.rs` read by `#[path]`, unchanged, as `make libc-test` builds it on its own. sh.rs's own 56 tests run there as well.
  - `the_word_where_it_goes_wrong` and `its_cost_is_bounded`, with a small made-up language: the word found, operators, bytes not characters; at most 12 verdicts for 400 words, 1 for a right line, 0 for one over `CHECK_MAX`.
  - `what_ends_too_soon`.
  - `a_syntax_error_is_shown_on_red_and_checked_once_a_line`, through `console::Grid`:
    - the second `|` of `ls | | wc` is on red, and the first is not;
    - moving the cursor asks the checker nothing;
    - mended, nothing is red.
  - `the_shells_own_errors_are_found_where_they_are`:
    - `echo a | | wc` gives the second `|`;
    - `echo a; fi; echo b` gives `fi`;
    - `ls )` gives `)`;
    - `echo >` gives `>`;
    - `if true` and `echo 'open` are unfinished, not errors;
    - nothing is run (the empty directory above).
  - `a_long_line_costs_little`: on a 2041-byte line wrong at its end, 11 parses, 4.5 ms in a release build and 34 ms in a debug build.
  - `what_the_boot_test_looks_for`: typed key by key, the second `|` is sent as `ESC[41m|`.
- The shell builds for x86_64.
- Boot keys (`SH1_KEYS`, with shell-10's `HIGHLIGHT=1`, in `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`): `echo a | | x` is typed, then dropped with Ctrl+U. The log must hold `41m|`.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`.
