# trap, alias, the rest of POSIX's builtins, local and pipefail (sh-1)

*Journal entry #NNN · sh-1, written on TheJat-WSL, 2026-12-09, in the night the user asked for all of the day's items to be worked. J120, J121, J122 and J123, in the `libc` lane; stacked on lanes-1.*

## Why

`sh` - the shell `sh -c`, `system()`, `popen()` and `make` use, and the language the keyboard's shell includes - refused by name the builtins most real scripts use: `trap` to clean up, `getopts` to read options, `command -v` to see if a program is there, `local` in functions. A script that used one stopped at once. The user chose to keep `sh` POSIX, with only `local` and `set -o pipefail` from bash (J123).

## What it is

All in `libc/src/sh.rs` and its tests, `sh_system.rs` (TheTaaJ's side) and one function in `spawn.rs`.

- **`trap`** (J120):
  - `trap ACTION SIGNAL...`, `trap '' SIGNAL` (ignored), `trap - SIGNAL` and a first operand that is a number (reset), `trap` and `trap -p [SIGNAL...]` (listed as commands that set them again).
  - Signals by name, with or without `SIG`, in any case, or by number. KILL and STOP are refused.
  - **EXIT** runs once when a script's shell ends - at the end of `run`, after `exit`, after `set -e` stops it - with `$?` the shell's status; an `exit` inside it sets the final status. The keyboard's shell calls `Shell::finish` when it ends.
  - **A signal's trap** runs between commands (`run_one`, after each list), as other shells run it, with `$?` put back after it unless it exits. On TheTaaJ, `sh_system` installs a handler through libc's `signal` that only sets a bit (`CAUGHT`). A system that cannot catch signals refuses the trap with a message, rather than keeping one that would never run.
- **`alias` and `unalias`** (J121):
  - The parser expands an alias at the start of each command (`Parser::expand_alias`). The alias's tokens are spliced in where its name stood, with the name's position, so a function's text kept for copies stays the script as written.
  - It is never expanded inside its own text (`alias ls='ls -F'` ends). One ending in a blank has the next word looked up too (`alias sudo='sudo '`), even when its text starts with another alias.
  - **A script is still read whole before it runs**, so one that cannot be read does not half run. But an alias must apply to the commands after it, so `Shell::run_text` runs the top-level lists one at a time, and after one that changed the aliases it reads the rest of the text again (`Script::ends` says where each list ends). `eval` and `.` run through it too.
  - A copy of the shell is given the aliases first, then the variables and functions, so the functions are read with them.
  - A here-document in an alias's text is refused.
- **The rest of POSIX's builtins** (J122):
  - `getopts`, with OPTIND and OPTARG, grouped options (`-ac`), values joined or apart (`-bX`, `-b X`), `--`, and the silent mode of a leading `:`.
  - `command NAME` (a function of the name passed over), `command -v` and `-V`, with `-p` and `--`.
  - `type`: alias, keyword, function, special builtin, builtin or the program's path.
  - `hash`: no table is kept, since every program is looked for as it starts; a name that would not be found is said.
  - `readonly`: assignments refused (and, outside a builtin, they end a script's shell, as POSIX says), `unset` refused, copies told.
  - `umask` in octal and symbolic forms, `-S`.
  - `ulimit -a -H -S -c -d -f -n -s -t -v`, through `getrlimit` and `setrlimit`.
  - `times`.
- **From bash** (J123):
  - `local`: each function call has its frame of variables to put back when it returns.
  - `set -o pipefail` (and `set -o NAME` for errexit, nounset and xtrace; `set -o` alone lists them). It is given to copies.
- **New `System` methods**, each with a default, so the keyboard's shell (`user/src/bin/shell.rs`, which implements `System`) builds unchanged: `pipeline_statuses`, `trap_signal`, `caught`, `find_program`, `limit`, `set_limit`, `set_umask`, `cpu_times`. `spawn::find_command` looks for a command as `start` does, so `command -v` says the path a run would use.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| When an alias applies | From the next top-level command; the rest is re-read | From the next script read only: an `alias` at the top of a script would do nothing. Reading a command at a time: a script that cannot be read would half run |
| Where aliases are expanded | The parser, token by token | Text substitution before lexing: quoting and positions would be wrong |
| A signal's trap | Run between commands, from a bit the handler sets | Run in the handler: the shell's state may be half changed there |
| A system without signals | `trap` of a signal refused | Kept: a cleanup that silently never runs |
| `local NAME` with no value | Keeps the value it has (dash, ash) | Unset (bash): scripts for `sh` are tested on dash |
| The new trait methods | Defaults, so `shell.rs` (MaK-WSL's) builds unchanged | Changing `pipeline`'s return type: the keyboard's shell would have to change in the same branch |
| `hash` | No table | A table: every program is looked for as it starts anyway |

## Bugs

1. **A pipeline's statuses for a copy of the shell crashed the test system.** Evidence: `pipefail_gives_the_last_failure_of_a_pipeline` panicked at `words[0]`. Cause: a compound command's copy has no words; the pretend system's new `pipeline_statuses` indexed the first. Fix: a copy's status as `pipeline` gives it. Proof: the test passes.
2. **`alias say='echo '` lost its trailing blank when `echo` was itself an alias.** Evidence: `say hi` printed `X hi`, not `X there`. Cause: expanding `echo` inside `say`'s text overwrote the mark of the word to look at next. Fix: the mark is moved as tokens are spliced in, and replaced only by an alias that itself ends in a blank. Proof: the test's `say hi` gives `X there`.
3. **Found in review: a copy's functions were read before its aliases.** `definitions()` wrote the functions first and the aliases after, so a function using an alias would not have it in a copy. Fix: the aliases first. Proof: the test checks the order.
4. **Found in review: `command -p -v ls` ran a program called `-v`**, and **`trap -p INT` set a trap whose command was `-p`.** Fix: `-p` is passed over before `-v` is looked for, and `trap -p` takes names. Proof: tests for both.
5. **An alias whose text ends a here-document badly said nothing of the alias.** The lexer's message now says `in the alias NAME:`.

Two first expectations in my tests were wrong, not the code: `$?` after a `while` loop is its last body command's (0), not `getopts`' 1; and a signal that comes as the first command (`trap` itself) ends runs its trap before the next command.

## How I checked it

- `make libc-test`: 58 tests of `sh.rs`, 11 new: pipefail, local, readonly, aliases (with an empty one, a blank-ending one, one inside its own text, copies), EXIT traps, signal traps, getopts, `command`/`type`/`hash`, `umask`/`ulimit`/`times`, the builtins' names.
- `make pipe64-test aarch64-pipe-test`: a new `posix.sh` run by `sh` on TheTaaJ, with real programs and real arguments. It prints `said: alias`, `local: inner`, `after: outer`, `sh: r: is read only`, `readonly: kept`, `opt: v`, `opt: o out`, `rest: file`, `/pipes`, `cd is a special shell builtin`, `0027`, `files: 32`, `pipefail: 3` and `trap: exit 4`, and `sh` exits with code 4. Both CPUs.
- `make libc64` builds with no warnings; the boot tests `tools/touched-parts.py` chose were run under the test64 lock.

## Not done

- **Copies of the shell are not given `set -e`** (nor `-u`, `-x`). That was so before this branch; POSIX says a subshell inherits them. Changing it could change how existing recipes behave, so it is written down for a branch of its own. `pipefail` is given to copies from the start.
- **`umask` does not yet reach new files**: libc's `umask` is a constant (022) and the file service makes files with its own modes. The builtin keeps and says the mask.
- **`times` cannot count the children's time**: the kernel counts each process's own CPU time (entry 114), and `sh` has no call that sums its children's.
- **Signals at the keyboard's shell**: `shell.rs` (MaK-WSL's) does not give `trap_signal` yet, so there `trap` of a signal is refused, and `command -v` finds builtins and functions but not programs. Told to MaK-WSL in the mailbox.
- **A signal's trap test on TheTaaJ**: the host tests cover traps against the pretend system; on TheTaaJ only the EXIT trap runs in `posix.sh`, because the disk has no program that sends `sh` a signal.

## What I learned

- A design rule of this shell, "read it all before running any", met a rule of the language, "an alias applies from the next command". Running the top-level commands one by one, and reading again only after an alias changes, keeps both.

## Testing note

- `make libc-test`: "58 passed" for `sh.rs`.
- `make pipe64-test` and `make aarch64-pipe-test`: "pipe64-test passed", "aarch64-pipe-test passed"; the `posix` part of the log has the lines above, and `"sh" exited with code 4`.
