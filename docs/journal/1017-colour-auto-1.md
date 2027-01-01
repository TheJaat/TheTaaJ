# ls colours by itself on the screen, never into a file or a pipe (colour-auto-1, K268)

*Journal entry #1017 · MaK-WSL/desktop, 2026-12-18. On `main`. TheTaaJ: lineedit/src/colour.rs (new), lineedit/src/lib.rs, lineedit/src/complete.rs, user/src/bin/ls.rs, docs/using-taaj.md.*

## Why

K268 asks for the prompt and `ls` in colour, the command highlighted as it is typed (known or not, strings, errors), and the history's suggestion greyed after the cursor. Searching first, most of it is built and in main:
- shell-5 (entry 522): PS1's colours, the command green or red as it is typed, the history's suggestion, `ls --color`;
- shell-10 (entry 542): the highlighting reads quotes (strings yellow, an open quote magenta);
- the word where the syntax goes wrong is marked red, with the reason greyed (in the guide, `docs/using-taaj.md`);
- shell-11: Tab's word read as the language reads it.

shell-5's Not done left one thing in this lane: **`ls` could not colour by itself on a terminal**, because a program could not tell a screen from a file or a pipe. So `ls --color` coloured always, and the guide suggested a function `lc` (it could not be named `ls`: it would call itself). Both obstacles are gone:
- `taaj::output_is_screen()` now answers whether standard output is the screen (the startup flag SCREEN; the same that libc's `isatty` reads);
- the shell has aliases (`alias` in `libc/src/sh.rs`), which are never expanded inside their own text (`Parser::expand_alias`).

## What changed

- **`lineedit::colour`** (new, pure logic, host-tested): GNU's `--color[=WHEN]` and the NO_COLOR rule (no-color.org).
  - `when_of`: `--color` alone is always (as shell-5's `ls --color` behaved, so a `/.shrc` using it keeps working); `=always|yes|force`, `=never|no|none`, `=auto|tty|if-tty` as GNU spells them; anything else is None.
  - `wanted(when, screen, environment)`: always and never are what they say, and beat the environment. Auto colours only on the screen, and not when `NO_COLOR` is set to anything but the empty string, nor when `TERM` is `dumb`. The last of a name in the environment wins.
  - A missing TERM is not taken as dumb: the shell keeps its own TERM unexported (shell-env-1), so a program started from it sees none, on `term`'s grid as on a serial console.
- **`ls`**: reads `command_line()` (for the environment) instead of `arguments()`. Its options are `-l` and any `--color[=WHEN]`, in any order; the last colour option wins, so `ls --color=never` overrules an alias. A `--color=` with an unknown WHEN is refused with exit 2 and `ls: --color=pink: WHEN is always, never or auto`, not taken for a path to list. With no colour option, plain, as before.
- **Completion**: ls's description offers `--color=auto` and `--color=never`, each with what it does.
- **The guide** (`docs/using-taaj.md`): the colours' paragraph says what auto does; the example `/.shrc` has `alias ls='ls --color=auto'` instead of `lc() { ls --color "$@"; }`.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| The default with no option | Plain, as before | Auto by default: the boot tests read `ls`'s output, and on AArch64 the serial port is the screen, where escapes show as text |
| Where the decision is | `lineedit::colour`, pure | In `ls.rs`: a no_std program, no host tests. lineedit is already `user`'s dependency, and the next program to colour (grep's matches, say) asks the same question |
| A missing TERM under auto | Coloured | Plain: TERM is the shell's own, unexported, so auto would never colour from the shell |
| NO_COLOR under always | Coloured | Plain: asking on the command line is the user's choice now; no-color.org allows it |
| An unknown WHEN | Refused (exit 2) | Listed as a path: `ls --color=pink` saying "not found" hides the mistake |

## Bugs

None found in this change. My second reading checked:
- `command_line()` is called once, as its comment requires (it reads the arguments' channel);
- `ls`'s own function `when` (a file's time) does not clash with the colour module's `When` (named by its path);
- a path that starts with `--color` would now be refused as an option: as in GNU's ls, `ls -- --colorful` is the way, but `ls` has no `--` yet (noted below).

## Tests

- `cargo test` in `lineedit`: all pass (64 + 67). Three new tests in `colour`:
  - `the_options_are_read_as_gnus`: every spelling, and `--color=`, `--color=pink`, `--colour`, `--colorx`, `--color=AUTO`, `-l`, empty refused;
  - `auto_colours_only_the_screen_and_only_when_nothing_says_no`: screen or not, NO_COLOR set or empty, TERM dumb or not, names that only contain those, the last of a name;
  - `asking_beats_the_environment`.
- `a_programs_description_gives_its_words`: `ls --c`, `ls --color=` and `ls -` offer the new WHENs.
- `cargo clippy --release --bin ls --bin shell` (x86_64 TheTaaJ): no warnings in the changed files.

## What is still missing

- **`ls --`**: a path starting with `-` cannot be listed by name.
- **Colour by more kinds**: executables, devices, GNU's LS_COLORS. TaajFS has no executable bit; a program's manifest could say.
- **Exporting TERM** from the shell (shell-env-1's note): then auto could also respect a terminal the shell knows reads no colours. Its own step, with the tests that read programs' output looked at first.
- **K268's "errors" in full**: what the line's syntax marks is built; a command's own errors (a file that does not exist, as fish shows) are not.

## The goals

Colour only where someone looks at it: a pipeline's bytes never depend on who reads them, and a user who asks for none gets none.

## Testing note

Tonight: `shell64-test` and `boot64-test` (ls without a colour option prints as before; the shell is rebuilt with the new description), `packages64-test` and `aarch64-test` (ls's other callers), and lineedit's host tests (`kernel64-test`). By hand in the terminal: `ls --color=auto` (blue directories), `ls --color=auto | cat` (plain), `NO_COLOR=1 ls --color=auto` with `export NO_COLOR` (plain), `alias ls='ls --color=auto'` then `ls` and `ls --color=never`, `ls --color=pink` (refused, exit 2). Results are added here before a merge.
