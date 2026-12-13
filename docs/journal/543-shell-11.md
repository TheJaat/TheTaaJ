# Tab inside quotes, and names put in inert (shell-11)

*MaK-WSL/desktop (Track B), 2026-12-10. From shell-10's "Not done". Stacked on `shell-10` (by merge, never rebased). It changes `lineedit` (`Editor::word_value`, `complete_noted`, `complete::context`), the shell's Tab call and `docs/using-taaj.md`.*

## Why

Tab read the word up to the cursor as typed, quotes and all, and put the rest of a name in as it was:
- `cat 'my fi` and Tab looked for files starting with `'my`, and found none;
- `cat my` and Tab on `my file` gave `cat my file`: two words;
- a file named `$(rm x)` put in by Tab ran `rm x` when the line was run.

Names on a disk are anyone's to choose, so what Tab puts in must be inert whatever the name holds.

## What it is

- **`Editor::word_value`**: the word the cursor ends, as the language reads it. It returns the text without quotes or escapes, and the quote open at the cursor. Blanks and operators inside quotes are part of the word.
- **`complete::context`** reads the line through `unquoted`. Quotes and escapes are taken out, and what they kept from the language is made a plain letter. So:
  - `cd 'my d` is `cd`'s first argument;
  - `'a;b'` ends no command;
  - `'pkg' add` finds `pkg`'s `add`;
  - `"$HO` is a variable, and `'$HO` is not.
- **`quote_for`**: the rest of a name, made inert where it goes, as the coordinator set out:
  - **Inside '...'**: a `'` closes, is escaped and reopens (`'\''`).
  - **Inside "..."**: `$`, backquote, `"` and `\` are escaped.
  - **Outside quotes**: anything the language acts on puts the rest in '...'. That is blanks, quotes, `\`, `;|&<>()`, `$`, backquote, globs (`*?[]`), `=`, and `#` or `~` at a word's start.
  - An open quote is closed after a whole name. A part common to several names is put in closed (`my' file '`), and the next Tab goes on from it.
  - **`$NAME` and `${NAME}`**, offered from the shell's own variables, go in as they are. Their braces are the expansion's.
- **Control characters (a newline among them)**: a name holding one is never completed and never shown in Tab's list. No quoting makes a newline in a typed line safe, and showing an escape would act on the terminal. The shell logs `[shell] Tab: N names with a control character left out`, so a file Tab cannot reach is not a mystery.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| A name with a control character | Left out, and counted in the log | Shown with `$'...'`: not POSIX, and sh-1 may not read it. Shown escaped as `\n` in the list: the list then shows a name that cannot be typed as shown |
| Outside quotes, a name with a special character | The rest put in '...' | Backslashes: harder to read, and a mistake in the set of characters escaped is a hole. '...' has one rule (`'`) |

## Bugs

1. **A name put in by Tab could run.** A file named `$(rm x)` or `` `touch y` `` gave a line that ran it.
   - Cause: the name was put in as it was.
   - Fix: `quote_for`.
   - Proof: `a_name_tab_puts_in_is_inert_whatever_it_holds`, read by the host's `sh` in an empty directory, which must stay empty.

## How I checked it

- `lineedit`'s host tests: 36 pass. Three are new:
  - `a_name_tab_puts_in_is_inert_whatever_it_holds`:
    - twelve names: `$(rm x)`, `a'b`, `a"b`, `` `touch y` ``, `a;touch z`, `a b`, `*`, `a\b`, `#c`, `~d`, `x=1` and `a&b|c>d`;
    - each completed after nothing, after `'`, after `"`, and after its first character typed by hand (when that is a letter);
    - each line read by the host's `sh` (`printf '%s|'`, the environment cleared, in an empty directory) must give the name whole, and the directory must stay empty;
    - also: `'x` → `'x'\''y'`, `"a` with `$`, backquote, `"` and `\` escaped, a plain name as before, `'my fi` → `'my file' `, a common part put in closed and the next Tab going on, `"$HO` → `"$HOME" `, `${P` → `${PS1} `.
  - `a_name_with_a_control_character_is_never_completed`: names with a newline or an escape are not put in and not listed. With another name beside them, that one is completed.
  - `the_context_reads_quotes`: quoted blanks, `;` and `<`; a quoted program's name; `$` in "..." and in '...'.
- The shell builds for x86_64.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`. They type Tab after `service st`, `$tabv` and `wc -`, and their results must be as before. No new boot keys: a file with a special name on the test disk would need a disk change for one check, and the rule is the host's `sh`'s, tested here.

## Not done

- **Quoting in Tab's list**: names are listed as they are (control characters left out), not as they would be typed.

## For the coordinator

- Merge after `shell-10`.
- The names the coordinator asked for (`$(rm x)`, `a'b`, `a"b` and one with a newline) are all in the tests. A name with a control character is refused, not shown: the log says how many were left out.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `lineedit`'s host tests: 36 pass. Three are new:
  - `a_name_tab_puts_in_is_inert_whatever_it_holds`:
    - twelve names: `$(rm x)`, `a'b`, `a"b`, `` `touch y` ``, `a;touch z`, `a b`, `*`, `a\b`, `#c`, `~d`, `x=1` and `a&b|c>d`;
    - each completed after nothing, after `'`, after `"`, and after its first character typed by hand (when that is a letter);
    - each line read by the host's `sh` (`printf '%s|'`, the environment cleared, in an empty directory) must give the name whole, and the directory must stay empty;
    - also: `'x` → `'x'\''y'`, `"a` with `$`, backquote, `"` and `\` escaped, a plain name as before, `'my fi` → `'my file' `, a common part put in closed and the next Tab going on, `"$HO` → `"$HOME" `, `${P` → `${PS1} `.
  - `a_name_with_a_control_character_is_never_completed`: names with a newline or an escape are not put in and not listed. With another name beside them, that one is completed.
  - `the_context_reads_quotes`: quoted blanks, `;` and `<`; a quoted program's name; `$` in "..." and in '...'.
- The shell builds for x86_64.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`. They type Tab after `service st`, `$tabv` and `wc -`, and their results must be as before. No new boot keys: a file with a special name on the test disk would need a disk change for one check, and the rule is the host's `sh`'s, tested here.
