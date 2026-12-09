# Completion beyond names, and sh-1's language at the keyboard (shell-6)

*Journal entry #NNN · shell-6, written on MaK-WSL (Track B), 2026-12-09, in the night of heavy development the user asked for. K267 (completion of options and arguments). Its base is a **detached merge of `shell-5` (b6cb8906) with TheJat-WSL's `sh-1` (c33d0069, itself on `lanes-1` and `spawn-1`)**, and TheKernel the same: term-1's d5659ac merged with sh-1's 71d0cb1. The merge had no conflicts outside the kernel pointer. sh-1's `libc/src/sh.rs` and `sh_system.rs` are TheJat-WSL's and are not changed here.*

## Why

- Tab completed only names: the first word as a command, any other as a file. `service st` Tab offered files; `echo $HO` Tab offered nothing.
- sh-1 (J120-J123) gave the language `trap`, `command -v`, `set -o pipefail`, `ulimit`, `umask` and `times` through new `System` methods, and implemented them for libc's `sh`. The keyboard's shell (`user/src/bin/shell.rs`, the `Keyboard` system) took the defaults: `command -v ls` found nothing, `pipefail` meant nothing, `trap` on a signal was refused, and an EXIT trap never ran, because the keyboard's shell never called `Shell::finish()`.

## What it is

- **`lineedit::complete`** (pure logic, host-tested):
  - `context(line up to the cursor)` says what is being completed: a command's name; a variable after `$` or `${`; a file after `<` or `>`; or argument N of a program, where options, redirections and their files are not counted, and assignments before the name are not the name.
  - `Spec::parse` reads a program's **description**. Each line is one rule:
    - `-x` is an option;
    - `N KIND-OR-WORDS` says what argument N is: `files`, `dirs`, `commands`, `services`, `variables`, `none`, or the words themselves;
    - `* ...` covers any other argument;
    - `#` starts a comment.

    A line it cannot read is skipped, and at most 256 lines are read.
  - `candidates(context, word, sources)` gives the words, sorted and once each.
  - `BUILT_IN` describes TheTaaJ's own programs and the shell's commands: `service`, `ls`, `cd`, `rm`, `cp`, `pkg`, `display`, `stty`, `setting`, `unset`, `set`, `trap` and others.
- **The keyboard's shell** (`Completing`, a `complete::Sources`):
  - files and commands as before (`completions`);
  - services from the registry's list;
  - variables from the language's own `set` listing, kept in memory and not shown;
  - descriptions from `/etc/complete/NAME` first, else the built-in ones. NAME must be a plain name, with no `/` or `..`.
- **sh-1's `System`, for `Keyboard`**, done as `sh_system.rs` does each:
  - `pipeline_statuses`: `run_pipeline` records each command's status while asked.
  - `find_program`: the root, then `/bin`, as `run_words` looks.
  - `limit` and `set_limit`: libc's numbers. Memory is the process's limit and can only be lowered; descriptors are libc's 32; the others have no limit.
  - `set_umask`: nothing, as libc's `umask` (TheTaaJ's files have no permission bits).
  - `cpu_times`: the shell's own time.
  - `trap_signal` and `caught`: **SIGINT only**. The keyboard's shell gets no other signal; its Ctrl+C is a key it reads. A caught INT runs its trap after the line that Ctrl+C stopped, or at the next line if Ctrl+C was pressed at the prompt. An ignored INT makes Ctrl+C stop no loop of the language's own.
  - `Shell::finish()` is called when a terminal's shell ends (`exit`, or its keys gone), so an EXIT trap runs. The first terminal's shell never ends, because `exit` there "stays", so its EXIT trap does not run.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where the descriptions come from | Files in `/etc/complete`, before built-in ones | Asking each program (`PROGRAM --complete`): a program started at every Tab costs tens of milliseconds, and a program that does not know the convention might act on the option. bash-completion's shell functions: a script per program, run by the shell at each Tab, is a language inside the language |
| The format | One rule a line, positional | A grammar (subcommands with their own options): more than the programs here need. A `Words` argument followed by a `services` argument covers `service start NAME` |
| Variables' names | The language's `set` listing, kept in memory | A new `pub fn` in sh.rs: TheJat-WSL's file, not changed here |
| Signals at the keyboard | SIGINT only, from the Ctrl+C key | Taking signals as libc does (`signal_setup` and a handler): the keyboard's shell is not a libc program, and it is sent no other signal |

## Bugs

### 1. `false | true` was 1 at the keyboard

- **Evidence.** Found while writing `pipeline_statuses`. `run_pipeline` calls `report` for each program, and `report` sets the line's status from any that failed. `false | true; echo $?` printed 1, where POSIX and libc's `sh` print 0.
- **Cause.** Before sh-1 nothing asked for a pipeline's per-command statuses, so "any failed" was the only status kept. The difference from POSIX was not tested.
- **Fix.** After the wait, the status is the last command's. `set -o pipefail` gets each command's status through `pipeline_statuses`.
- **Proof.** boot64-test types `set +o pipefail; false | true; echo plain=$?` and expects `plain=0`, and with `-o pipefail` expects `pipefail=1`.

### 2. The first test of `context` counted a redirection's file as an argument

- **Evidence.** `cargo test` in `lineedit`: `context("cat < no")` came out as argument 2 of `cat`, and `cat < notes.txt ` likewise.
- **Cause.** Words were split at spaces only, and `<` was a word like any other.
- **Fix.** The word after `<` or `>` is a file, whatever the program (`Context::File`). Redirections and their files are not counted among the arguments, including the `2>err` form.
- **Proof.** The test `the_context_is_read_from_the_line`.

### 3. The boot test's pattern for the completed line lost its `\`

- **Evidence.** The first boot64-test: `FAIL: no output matching "\[shell\] line: .echo $tabvar ."`. The log had the line, `[shell] line: "echo $tabvar " (process 63)`, so the completion had worked.
- **Cause.** The Makefile's `\$$tabvar` reaches the checker as `$tabvar`: the backslash is lost on the way through make and the shell, and a bare `$` in a regular expression is the end of the line.
- **Fix.** `[$$]tabvar`: a `$` in brackets needs no backslash.
- **Proof.** The second boot64-test.

## How I checked it

- **`cargo test` in `lineedit/`**: 27 tests, 4 of them new:
  - the context read from the line;
  - descriptions giving words, kinds and options, including a description of one's own;
  - variables after `$` and `${`;
  - a description read forgivingly: bad lines skipped, the last line for an argument wins, the 256-line cap, and every built-in description says something.
- **`cargo build --release`** of the shell, against sh-1's `System`.
- **boot64-test** (with smp64-test) and **gui64-test**, and **aarch64-test** and **aarch64-gui-test**: the parts `tools/touched-parts.py` picks.
  - The new keyboard lines (`SH1_KEYS`, `EXPECT_SH1`):
    - `command -v ls`;
    - pipefail on and off;
    - `trap 'echo bye' EXIT` listed by `trap`;
    - `trap 'echo got int' INT`, then Ctrl+C at the prompt, then `true`, prints `got int`;
    - `service st` Tab Tab lists `start status stop`;
    - `echo $tabv` Tab becomes `echo $tabvar `.
  - gui-test: the second terminal's shell gets `trap 'notify bye from the trap' EXIT`, and its `exit` logs the notification.

- **Where the boot tests ran:** on one detached merge of term-3, shell-6 and toolkit-1 in TheTaaJ-desktop (66a4ad70, TheKernel cb8a915), under the lock. boot64-test, gui64-test, edit64-test, aarch64-test, aarch64-gui-test and aarch64-edit-test all passed, the last run after bugs 1-3 of the three journals were fixed. The branches change different files, apart from merges of shell.rs and gui-test.sh where each side was kept whole.

## Not done

- Options' descriptions (the text after an option in a description) are kept in the file but not shown. A list with descriptions is a later step.
- Subcommands with their own argument lists (`pkg add FILE` vs `pkg remove NAME`): one list per position for now.
- `/etc/complete` files for the ported programs (TCC, LLVM): none written yet; the format is in `docs/using-taaj.md`.

## For the coordinator

The K267 item row (on `spawn-1`) should get "Built on branch shell-6". sh-1's keyboard hooks are in; sh-1 must be merged before or together with this branch.

## Testing note

- At the prompt: `service ` Tab Tab; `service status ` then a letter and Tab; `ls -` Tab; `cd ` Tab (directories only); `echo $` Tab Tab.
- `echo '1 red green' > /etc/complete/mine` (with the directory `/etc/complete` made first), then `mine ` Tab Tab offers red and green.
- `set -o pipefail; false | true; echo $?` prints 1; without pipefail it prints 0.
- In a second terminal: `trap 'notify bye' EXIT`, then `exit` shows the notification.
