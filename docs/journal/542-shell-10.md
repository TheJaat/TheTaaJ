# The highlighting reads quotes (shell-10)

*MaK-WSL/desktop (Track B), 2026-12-10. K268's rest, from shell-5's "Not done" ("the highlighting does not look into quotes"). Stacked on `shell-9` (by merge, never rebased). It changes only `lineedit` (`styles_of`), the Makefile's boot keys and `docs/using-taaj.md`.*

## Why

shell-5's highlighting split the line at every blank and operator, quoted or not. So:
- `'ls'` was red, though the shell runs `ls`;
- in `echo 'a;b'`, the `b'` after the quoted `;` was taken for a command's name and shown red;
- `X="a b" ls` coloured `b"` as the command, not `ls`.

K268 also asks for strings to be shown as strings, as fish and zsh do.

## What it is

- **`scan_word`** reads a word as the language does:
  - single quotes keep everything;
  - in double quotes, `\` escapes the next character;
  - outside quotes, `\` escapes any one character;
  - a word runs on through quoted blanks and operators.

  It gives the word's text without quotes, whether any of it was quoted, whether a `$` or a backquote makes it (outside single quotes), each quoted part's place, and a quote left open.
- **`styles_of`**:
  - **A command's name** is looked up without its quotes: `'ls'` and `e"ch"o` are known.
  - A quoted keyword (`'if'`) is a command's name, not a keyword, as in POSIX sh. A command after it is then an argument.
  - A name made by `$` or a backquote (`$cmd`, `"$c"`, `` `w` ``) is not known until it runs, so it is left plain rather than shown red.
  - **Arguments**: each quoted part is yellow (SGR 33), quotes and all.
  - **A quote not closed by the line's end**: its quote mark is magenta (35), the rest a string. Enter there asks for more at PS2's prompt; it is not an error.
  - **Assignments** before the command (`X="a b"`) keep their strings' colour and are not the command. `'X=1'` is quoted before its `=`, so it is no assignment: it is a command's name.
  - **A comment** (`#` at a word's start) is left as typed, to the line's end.
- `docs/using-taaj.md`: the colours.

## Bugs

shell-5's own, fixed here:

1. **A quoted operator was read as an operator.** In `echo 'a;b'`, `b'` was coloured as a command, red.
   - Cause: words were split at `;` inside quotes.
   - Fix: `scan_word`.
   - Proof: `quotes_are_read_as_the_language_reads_them`, the `'x;y'` case.
2. **A quoted command's name was red.** `'ls'` was looked up with its quotes.
   - Fix: the name is looked up without its quotes.
   - Proof: the same test.

## How I checked it

- `lineedit`'s host tests: 33 pass. Two are new, read through `console::Grid`, the terminal's own parser:
  - `quotes_are_read_as_the_language_reads_them`:
    - quoted names (`'ls'`, `e"ch"o`) green;
    - strings yellow;
    - `'x;y'` one string;
    - a quoted `if` red, with the word after it plain;
    - `$cmd`, `"$c"` and `` `w` `` plain;
    - an open quote's mark magenta, in an argument and in a command's name;
    - `\;` not an operator;
    - `X="a b" ls`;
    - `'X=1' ls`;
    - a comment.
  - `a_closed_string_is_sent_whole_in_its_colour`: typed key by key, the closing quote redraws the string from its opening quote as `ESC[33m'a b'`. This is what the boot test looks for.
- The shell builds for x86_64 (only `lineedit` changed).
- Boot keys (`SH1_KEYS`, at their end, in `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`):
  - `HIGHLIGHT=1`, then `echo 'q q' hl`, then `unset HIGHLIGHT`;
  - the log must hold `33m'q q'`.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`.

## Not done

- **Errors highlighted before Enter** (K268's "errors"): only an open quote is marked. A parse of the whole line at each key (sh-1's parser is TheJat-WSL's) could mark `| |` or a lone `)`.
- **Known commands read once a prompt**, as shell-5 left it.
- **Tab's word** (`Editor::word`) still does not read quotes: `cat 'my fi` and Tab completes from `'my`.

## For the coordinator

- K268's highlighting now reads quotes.
- Merge after `shell-9`.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `lineedit`'s host tests: 33 pass. Two are new, read through `console::Grid`, the terminal's own parser:
  - `quotes_are_read_as_the_language_reads_them`:
    - quoted names (`'ls'`, `e"ch"o`) green;
    - strings yellow;
    - `'x;y'` one string;
    - a quoted `if` red, with the word after it plain;
    - `$cmd`, `"$c"` and `` `w` `` plain;
    - an open quote's mark magenta, in an argument and in a command's name;
    - `\;` not an operator;
    - `X="a b" ls`;
    - `'X=1' ls`;
    - a comment.
  - `a_closed_string_is_sent_whole_in_its_colour`: typed key by key, the closing quote redraws the string from its opening quote as `ESC[33m'a b'`. This is what the boot test looks for.
- The shell builds for x86_64 (only `lineedit` changed).
- Boot keys (`SH1_KEYS`, at their end, in `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`):
  - `HIGHLIGHT=1`, then `echo 'q q' hl`, then `unset HIGHLIGHT`;
  - the log must hold `33m'q q'`.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`.
