# A prompt of one's own, and a shell in colour (shell-5)

*Journal entry #NNN · shell-5, written on MaK-WSL, 2026-12-09, at the user's request: "we have to do entire development today only" - K266 (PS1 and PS2) and K268 (colours, highlighting, suggestions). Stacked on term-1 (K269), whose terminal reads the colours.*

## Why

- **The prompt was fixed.** It was "taaj:/docs> ", and could not be changed. bash, zsh and every other shell let it be set: the directory, the time, the last command's status, colours.
- **A command could not go over lines.** A line that ended in the middle of an `if`, a quote or a `|` was an error, where other shells ask for the rest with PS2.
- **Colours** (K268): since term-1 the terminal can show them, and fish and zsh users expect
  - the command typed coloured by whether it exists, a typo seen before Enter;
  - the history's suggestion in grey, taken with Right;
  - `ls` telling directories from files at a glance.

## What it is

- **PS1 and PS2** (K266), the shell's variables, read at every prompt, so a `/.shrc` that sets them sets the prompt:
  - unset, PS1 is `taaj:\w> ` - the prompt there has always been - and PS2 is `> `;
  - the escapes are bash's: `\w` the directory, `\W` its last name, `\u` the user (`$USER`, else "user"), `\h` the machine (`$HOSTNAME`, else "taaj"), `\t` the time (HH:MM:SS, UTC), `\$`, `\?` the last command's status, `\e` ESC for colours, `\n`, `\\`; `\[` and `\]` are accepted and dropped;
  - a prompt's colours take no room: the line editor counts only what shows (`lineedit::visible_cells`).
- **A command over several lines** (K266): when the language says a line ended too soon, the shell keeps it and asks for the next at PS2. That covers an `if` with no `fi`, a `|` or `&&` with nothing after it, a quote, `$(` or `${` not closed, a here-document with no end line, and a `\` at the end.
  - The lines are run together when they make a whole command.
  - Ctrl+C drops them.
  - `echo >` is still an error at once, as in bash.
- **Colours** (K268), when `/.shrc` asks for them:
  - `HIGHLIGHT=1`: the command typed is green if the shell knows it, red if not. A command is the first word, the first after `;`, `|`, `&`, `(` or a keyword such as `then` or `do`, past any `NAME=value`. Known means the shell's own commands, the language's builtins and keywords, the programs on the disk (Tab's list), or a path.
  - `SUGGEST=1`: the newest history line that starts with what is typed is shown after the cursor in grey, cut to the row. **Right** (or Ctrl+F) at the end of the line takes it; Enter runs only what was typed.
  - **`ls --color`**: directories in bold blue, links in cyan.
- **`docs/using-taaj.md`** has a `/.shrc` that turns it all on.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Colours by default | Off: `/.shrc` turns them on | On: the boot tests read the shell's output on the serial console and count the screen's text pixels by colour; and a serial console would show the sequences as text |
| How the colours are turned on | Shell variables (`HIGHLIGHT`, `SUGGEST`) | `set -o` options: they are the language's (`libc/src/sh.rs`, the libc lane's) |
| `ls`'s colours | `ls --color` | By itself on a terminal: a program cannot yet tell a screen from a file or a pipe (no isatty), and the colours in a file are noise. A shell function in `/.shrc`, `lc`, runs `ls --color` (not named `ls`: it would call itself, and there is no `command` builtin; `/bin/ls` by its path is not given the file service) |
| PS1's `$VARIABLES` | Not expanded: the value is read as it is, then its backslash escapes | bash's promptvars: needs the value re-parsed as a word by the language, whose quoting rules make that a project of its own; `\?` and the rest cover what prompts use |
| Where the prompt's escapes are | `lineedit::expand_prompt`, pure logic | In `shell.rs`: not testable on the host |
| What "known" means | Tab's list, asked at each prompt while HIGHLIGHT is on | Looked up at each key: a file service request per key |
| When a line is unfinished | The language's own syntax errors that mean "ended too soon" (`sh::parse`) | A second parser in the shell: two grammars to keep in step |

## How it was written

1. `lineedit` first, on the host:
   - styles for each character, and `show` drawing again any character whose style changed;
   - the suggestion;
   - `visible_cells` and `expand_prompt`.

   Its new tests read the output through `console::Grid`, the terminal's own grid, so the colours are checked as the screen shows them.
2. Then `shell.rs`: the prompt from PS1 and PS2, the colours read at each prompt, the lines kept for PS2.
3. Then `ls --color`.

## Bugs

### 1. The boot test's unclosed quote and lone pipe ate the lines after them

- **Evidence.** The first boot64-test of shell-5: `FAIL: "out" does not hold what > and >> put there`. The log has `[shell] line: "echo \"unclosed" - not finished, PS2 for the next`, and every line after it is "not finished" too: `echo first > out`, `cat out`, `wc long` and the rest.
- **Cause.** Not a bug in PS2: the test typed `echo "unclosed` and `echo end\` and expected "syntax error" at once, which is what a shell without PS2 does. With PS2 the quote stays open, as in bash, so each line after it was read as more of the quoted text.
- **Fix.** The test now types what PS2 is for. `echo "unclosed`, then `still"`, prints two lines. `echo end\`, then `ing`, prints `ending`. EXPECT_QUOTE looks for `unclosed`, `still` and `ending` in place of the two syntax errors. The messages themselves are still checked by sh.rs's own tests.
- **The second run** found the same kind of check further on: `ls |` alone was typed, and `syntax error: the end where a command should be` expected (`FAIL: no output matching ...`). The log showed `"ls |\nls | nosuch2"` run as one command. Now the test types `echo two words |` and then `wc`, and expects `1 line, 2 words, 10 bytes`.
- **Proof.** boot64-test and aarch64-test: see How I checked it.

### 2. A function's closing brace was red

- **Evidence.** The typed session on AArch64 (below), with HIGHLIGHT=1. `lc() { ls --color "$@"; }` showed `\e[31m}\e[0m`: the `}` was red.
- **Cause.** After `;` a command is expected, and `}` was not in the list of the language's words, so it was taken as an unknown command.
- **Fix.** `}` is in `KEYWORDS`.
- **Proof.** `the_command_is_green_if_known_and_red_if_not` now types `f() { ls; }` and finds the `}` green.

### 3. `/bin/ls` gets no files

- **Evidence.** The same session: `/bin/ls --color` said `ls: started without the file service` and exited with 2.
- **Cause.** Init gives a program what its manifest says when it is started by its name. Run by its path, `ls` was given nothing. This is not new: `/bin/ls` was like this before shell-5.
- **Fix.** None in this branch. The suggested `/.shrc` function is now `lc() { ls --color "$@"; }`. It cannot be named `ls`: it would call itself, and the language has no `command` builtin. Noted in Not done.
- **Proof.** The guide and the testing note show `lc`.

## How I checked it

- **`cargo test` in `lineedit/`: 23 tests, 5 of them new.** The colours are read through `console::Grid`, the terminal's own grid:
  - a prompt's colours take no room, and the line is edited in place after one;
  - every escape of `expand_prompt`;
  - the command green or red, coloured again as it becomes a known one, after `|`, past `X=1`, after keywords, a function's braces;
  - the suggestion: shown in grey, replaced as typing goes on, gone when nothing matches, taken by Right, left out when Enter runs the line, cut to the row, gone when the cursor moves back;
  - nothing of it unless asked for: no ESC in the output.
- **`unfinished`'s messages** (`sh::parse`), probed with sh.rs built on its own as `make libc-test` builds it:
  - `the end where 'then' should be` and the like for `if`, `while`, `case`, `{`, `|` and `&&`;
  - the quote, `$(` and `${` errors;
  - the here-document error and `a \\ at the end`;
  - `echo >` gives `the end after '>', where a file should be`, which is left out.
- **A typed session on AArch64**, whose serial port is its screen, so the prompts are in the log:

  | Typed | Shown |
  |---|---|
  | `PS1='\u@\h:\W (\?)\$ '`, then `false` | `user@taaj:/ (0)$ false`, and the next prompt `user@taaj:/ (1)$` |
  | `if true`, `then echo ps2works`, `fi` | `> ` for the second and third lines, then `ps2works`; the log runs `"if true\nthen echo ps2works\nfi"` as one |
  | `HIGHLIGHT=1`, then `echo hi` | `\e[31me\e[0m...` while it is `ech`, then `\e[32mecho\e[0m hi` |
  | `nosuchcmd` | red throughout; `unknown command`, then `(127)` in the prompt |
  | `SUGGEST=1`, then `l` after `ls() {...}` was typed | `\e[90ms() { ... }` after the cursor |

- **The boot tests**, under the lock: boot64-test (with smp64-test), gui64-test, aarch64-test and aarch64-gui-test, the parts touched-parts.py picks - all passed on the third run, after bug 1's two fixes to the test. The default prompt, with no PS1, is the one the tests have always read.

## Not done

- **PS1's `$VARIABLES` are not expanded** (bash's promptvars): `\?` gives the status.
- **`ls` cannot colour by itself on a terminal**: `--color` asks for it.
- **The highlighting does not look into quotes**: a quoted command name is coloured as typed.
- **Known commands are read at each prompt**, not as the disk changes while a line is typed.
- **Programs get no `$PS1`**: no environment yet.
- **A program started by its path (`/bin/ls`) gets no files**: init gives a program its manifest's handles only when it is started by name. So `ls --color` is reached through a function of another name (`lc`).

## What I learned

- **A boot test can check behaviour that a new feature changes on purpose.** An unclosed quote being an error at once was such a check. When a line typed in a test means something new, the test should type the new meaning, not be worked around.
- **AArch64's serial screen is the place to read what only the screen shows** (the prompt, the colours), with no picture to compare.

## Testing note

- `cargo test` in `lineedit/` (the prompt's escapes, the colours through the terminal's grid).
- On TheTaaJ, in `/.shrc`:

```
PS1='\e[1;32m\u@\h\e[0m:\e[1;34m\w\e[0m (\?)\$ '
HIGHLIGHT=1
SUGGEST=1
lc() { ls --color "$@"; }
```
