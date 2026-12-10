# `$VARIABLES` in PS1 (shell-8)

*MaK-WSL/desktop, 2026-12-10. Stacked on `term-10`. The rest of K266: shell-5 listed it as not done.*

## Why

shell-5 gave PS1 and PS2 bash's backslash escapes, but left `$VARIABLES` unexpanded, because the value would have to be parsed again as a word of the language. A prompt like `PS1='$USER on \h ($(git-branch))> '`, or one with a colour kept in a variable, is common in bash.

## What it is

It follows bash's promptvars, with the coordinator's rule: **expand once**.

- **`lineedit::prompt_word(template, facts)`** turns the template into one double-quoted word of the language:
  - The escapes are decoded first (`decode_prompt`, which `expand_prompt` now shares).
  - What an escape gives (the directory, the user, the time, the status, `\$`, `\\`) is quoted: each `\`, `$`, `` ` `` and `"` gets a backslash. So a directory named `$(rm x)` in `\w` is shown as it is, never run.
  - The template's own `"` is quoted too, so the word ends where it should. Its `$` and `` ` `` are left for the language.
- **`shell.rs`'s `prompt`:**
  - A template with a `$` or `` ` `` goes through `prompt_word`, then `language.fields_of` (one expansion), and the result is shown.
  - A template the language cannot parse (an unclosed `$(`, say) is shown with its escapes only, as before.
  - A template with neither, the default among them, takes exactly the old path.
- **Once:** the language does not expand the result of an expansion again (POSIX), so a variable holding `$(echo no)` shows those characters.
- **`$?`** in PS1 reads the last command's status. A `$(...)` in the prompt does not change it (sh.rs sets `substituted`, which only a command of assignments alone reads, and resets it before each command).
- The expanded prompt is logged (`[shell] the prompt, expanded: "..."`), only for a prompt with expansions: on the PC the prompt goes to the screen alone, and the boot test reads the log.
- `docs/using-taaj.md`: the prompt paragraph.

**Not changed:** libc's sh.rs (TheJat-WSL's): `fields_of` was already public.

## Bugs

None found.

## How I checked it

- `lineedit`'s host tests: 28 pass. The new `a_prompt_s_variables_expanded_once` checks the word with the host's own POSIX `sh`, as an independent judge of the quoting:
  - a directory holding `$(echo ran)`, `` `echo ran` ``, `\$X` and `"` is printed as it is;
  - the template's `$X`, `${Y-none}`, `$(echo cmd)` and `$((1+2))` are expanded, and `\$`, `\?` and `"q"` come out right;
  - `X` holding `$(echo ran)` is shown, not run;
  - colours and escapes are as before;
  - with nothing to expand, the result is the same as `expand_prompt`'s.
- `shell` builds for x86_64 and AArch64.
- **Boot tests: for the night:** `boot64-test` and `aarch64-test`. `LANGUAGE_KEYS` now types:
  - `PS1='[$x:$((2+3))]> '`, which must log the prompt `[inner:5]> ` (`x` is the language test's `$(echo inner)`);
  - `x='$(echo no)'`, which must log `[$(echo no):5]> `, not run;
  - `unset PS1`.
  These are two new `EXPECT_LANGUAGE` patterns.

## For the coordinator

- K266 is done: every part is built.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `lineedit`'s host tests: 28 pass. The new `a_prompt_s_variables_expanded_once` checks the word with the host's own POSIX `sh`, as an independent judge of the quoting:
  - a directory holding `$(echo ran)`, `` `echo ran` ``, `\$X` and `"` is printed as it is;
  - the template's `$X`, `${Y-none}`, `$(echo cmd)` and `$((1+2))` are expanded, and `\$`, `\?` and `"q"` come out right;
  - `X` holding `$(echo ran)` is shown, not run;
  - colours and escapes are as before;
  - with nothing to expand, the result is the same as `expand_prompt`'s.
- `shell` builds for x86_64 and AArch64.
- **Boot tests: for the night:** `boot64-test` and `aarch64-test`. `LANGUAGE_KEYS` now types:
  - `PS1='[$x:$((2+3))]> '`, which must log the prompt `[inner:5]> ` (`x` is the language test's `$(echo inner)`);
  - `x='$(echo no)'`, which must log `[$(echo no):5]> `, not run;
  - `unset PS1`.
  These are two new `EXPECT_LANGUAGE` patterns.
