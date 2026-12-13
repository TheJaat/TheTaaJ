# Tab says what options do; subcommands have their own arguments (shell-9)

*MaK-WSL/desktop (Track B), 2026-12-10. K267's rest, from shell-6's "Not done". Stacked on `term-11` (by merge, never rebased). It changes `lineedit` (the `complete` module and the editor's Tab list), `shell.rs`'s Tab and the Makefile's run disks and boot keys. sh-1's files (`libc/src/sh.rs`, `sh_system.rs`) are TheJat-WSL's and are not changed.*

## Why

shell-6 left three things undone:
- A description's text after an option was kept, but never shown. fish and zsh show what each option does, and that is most of what makes completion of options worth having.
- Arguments were counted for the program as a whole. `pkg add FILE` and `pkg remove NAME` could not differ, so `pkg remove` offered files.
- The ported programs (TCC, LLVM) had no descriptions.

## What it is

- **`lineedit::complete`**:
  - **Option notes.** In a description, the text after an option is what it does: `Spec::notes`, `Spec::note`. If an option is described twice, the last line wins, and the option is listed once.
  - **Subcommands.** A line `WORD RULE`, where RULE is an option, `N ...` or `* ...`, is a rule for subcommand WORD (`Spec::sub`), counted from the subcommand. For example, `add * files` and `add -f  force`.
    - Only one level deep, and at most `SUBS_MAX` (64) subcommands.
    - A line that was skipped before (`foo bar`: a word not followed by a rule) is still skipped.
  - **`Context::Argument`** has `first`: the first argument when the word is a later one. After a known subcommand, its rules apply (position counted from it), and its options are offered with the program's. A word that is not a subcommand keeps the program's rules.
  - **`candidates_noted`** gives the words and the notes of the options among them. `candidates` is now a wrapper over it.
  - **Built-in notes** for `ls`, `rm`, `cp`, `ln`, `wc`, `command`, `unset`, `export`, `readonly`, `set`, `trap` and `kill`. `pkg` has subcommands: `add * files`, `remove * none` and `list * none`. Before, it offered files everywhere.
- **`Editor::complete_noted`** (`complete` passes no notes):
  - A list with any notes is one word a row. The notes are in a column after the longest word, kept within a third of the screen, and each note is cut at the screen's edge, so the list never wraps and the prompt keeps its place.
  - Control characters in a note are dropped: descriptions are files anyone may write, and an escape must not reach the terminal.
  - Without notes, the list is rows of words as before.
- **The shell**'s Tab uses both. Its log says `[shell] Tab listed N names, M with what they do: ...` when there are notes. Without notes, the line is unchanged.
- **`user/complete/`**: descriptions for `tcc`, `clang`, `ld.lld`, `llc` and `llvm-mc`. Every option says what it does.
  - The Makefile's `put-complete` puts them in `/etc/complete` on the x86_64 and AArch64 run disks.
  - The LLVM disks are run disks too (`llvm-put` makes one first), so they get them.
- `docs/using-taaj.md`: notes and subcommands.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How a subcommand's rules are written | `WORD RULE`, one line each, in the same file | A section per subcommand (`[add]`): a format with state across lines, and a torn file would put rules in the wrong section. Nested subcommands: none of TheTaaJ's programs have them; `git remote add` can still be described one level down |
| Where the list shows notes | One word a row, notes in a column | Notes after each word in the rows of words: they would not line up, and long ones would wrap |
| Notes for subcommand words (`add  install a package`) | Not now | `N WORDS` lines list words; a note each needs a line each, a second form for the same thing |

## Bugs

None found.

## How I checked it

- `lineedit`'s host tests: 31 pass. Three are new:
  - `subcommands_have_their_own_arguments_and_options_say_what_they_do`:
    - `pkg add` gives files and `pkg remove` gives services (in the test's description);
    - a word that is not a subcommand keeps the program's rules;
    - a subcommand's option is offered after it only;
    - notes are sorted and given only for options that match;
    - lines that said nothing before still say nothing;
    - at most 64 subcommands.
  - `tab_lists_options_with_what_they_do` (the editor, on a 40-column screen):
    - the notes line up;
    - a long note is cut at the edge, and no row passes 40 columns;
    - a word without a note stands alone;
    - with no notes, the list is rows as before;
    - an escape in a note never reaches the screen.
  - `the_ported_programs_descriptions_read`: every line of the five files is read, and every option has a note.
- `shell` builds for x86_64 and AArch64. `make -n run-disk` puts the five files.
- Boot keys (`SH1_KEYS`, in `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`): `wc -` with Tab twice must log `Tab listed 3 names, 3 with what they do: -c -l -w`, and the screen must show the row `-c  bytes`.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`.

## Not done

- **Notes for subcommands' and arguments' words** (see the table).
- **Installed packages' names after `pkg remove`**: there is no kind for them. It offers nothing now, which is better than the files it offered before.
- **A boot check of an `/etc/complete` file**: the boot test's disk is not a run disk. The files are host-tested.

## For the coordinator

- K267 is now built in full.
- Merge after `term-11`.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `lineedit`'s host tests: 31 pass. Three are new:
  - `subcommands_have_their_own_arguments_and_options_say_what_they_do`:
    - `pkg add` gives files and `pkg remove` gives services (in the test's description);
    - a word that is not a subcommand keeps the program's rules;
    - a subcommand's option is offered after it only;
    - notes are sorted and given only for options that match;
    - lines that said nothing before still say nothing;
    - at most 64 subcommands.
  - `tab_lists_options_with_what_they_do` (the editor, on a 40-column screen):
    - the notes line up;
    - a long note is cut at the edge, and no row passes 40 columns;
    - a word without a note stands alone;
    - with no notes, the list is rows as before;
    - an escape in a note never reaches the screen.
  - `the_ported_programs_descriptions_read`: every line of the five files is read, and every option has a note.
- `shell` builds for x86_64 and AArch64. `make -n run-disk` puts the five files.
- Boot keys (`SH1_KEYS`, in `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`): `wc -` with Tab twice must log `Tab listed 3 names, 3 with what they do: -c -l -w`, and the screen must show the row `-c  bytes`.
- **Boot tests: for the night:** `boot64-test`, `boot64-uefi-test` and `aarch64-keys-test`.
