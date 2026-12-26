# One shell language: `2>`, `2>&1`, `>&2` and here-documents at the keyboard (j82-shell-1)

*Journal entry #NNN · MaK-WSL, 2026-12-25. On main 831046758 (TheKernel e5ffca9). Item J82 (docs/items/era-20.md).*

## Why

J82 is one shell language: a line typed at the keyboard and the same line in a script run by `sh` should mean the same. Since entry 339 the keyboard's shell parses and runs with libc's `sh.rs`, but it could only *do* three redirections itself - `< FILE`, `> FILE`, `>> FILE` - and refused the rest by name ("2> FILE: not at the keyboard yet"). J82's row (checked 2026-12-12) left three things:

1. **an environment for the programs it starts** - already done, by shell-env-1 (entry 973): `NAME=value`, `export`, `unset`, `$NAME`, `NAME=value COMMAND`, through `abi::init::ENVIRONMENT`. Nothing to build again; the row is corrected;
2. **`2>` and `N>&M`**;
3. **here-documents**.

This entry does 2 and 3. Search before starting: `git log --all -i --grep=J82` (entries 339, dot-sh-1, shell-env-1), the items, the journals; nothing on any branch did these in `shell.rs`. libc's `sh` (TheJat-WSL's) already parses and expands all of them: nothing in `sh.rs` is changed.

## What libc's sh does, and so what the keyboard does now

From `sh.rs` (`Redirection`, `redirections`, the here-document reader) and POSIX 2.7:

- `N> FILE`, `N>> FILE`: the file emptied (made) or added to, before the command runs;
- `N>&M`: N becomes a copy of what M is *at that point*: redirections are done left to right, so `ls > f 2>&1` sends both to f and `ls 2>&1 > f` sends the errors where the output was (the screen) and the output to f;
- `<< END`: the lines up to `END` are the input, with `$NAME`, `$(...)` and `$((...))` expanded unless any part of the word is quoted (`<<'END'`, `<<"END"`); `<<- END` takes the leading tabs off each line and off the end line. `sh.rs` hands over the text already expanded (`Redirection::Here`).

The keyboard's shell now does `2> FILE`, `2>> FILE`, `2>&1`, `>&2` (`1>&2`), and `<<`/`<<-`, for programs, pipelines, builtins (`cd nowhere 2> err`), compound commands (`{ ...; } 2>&1`) and subshells, with that meaning.

`<<<` (a here-string) is not POSIX and `sh.rs` does not parse it: adding it there is libc's sh's step, not this shell's - it is not "cheap" without changing TheJat-WSL's parser, so it is left out.

## Design

**Resolving (`lineedit/src/redirect.rs`, new, pure).** `resolve(steps)` applies a command's redirections left to right and says where standard input comes from (`Input::File`, `Input::Text`), and where standard output and standard error end up: `Target::Output` (where the command's output was going), `Target::Errors` (where its errors were going) or `Target::File(name)`; and every output file named, in order, to be made or emptied (`> a > b` empties both, as any shell does). It is pure so that it is tested on the host. Refused, by name, with what *is* there in the message: descriptors other than 0, 1 and 2 (`3> FILE`, `2>&3`, `4<< END`), `N>&-` and `N<> FILE` - a program here is given standard input, output and error and nothing else, so there is nothing for them to reach. Copies of themselves (`>&1`, `2>&2`, `<&0`) change nothing.

**Places (`shell.rs`).** The shell makes the targets whole: `Place::Screen`, `Pipe` (the next command), `File(whole path)` or `Memory` (`$(...)`, before a `|`), putting in what the line's output and errors are *before* the command's own redirections (`commands`, and `redirect` for a builtin). A pipeline's first command alone may have an input, its last alone an output other than the pipe (as before); any command may send its errors anywhere.

**A program's standard error.** `errors_end` gives each program:
- nothing special (the screen) when the errors go to the screen;
- **a copy of its output's channel** when errors and output go to one place (`2>&1`, `> f 2>&1`, or into the next program): one channel, so the two stay in the order they were written;
- otherwise **a channel of its own** whose other end the job keeps (`Job::errors`, `Pumped`) and `attend` reads, adding to the file as it does for `> FILE` - or, inside `$(...)`, to the output kept (`$( { a | b; } 2>&1 )`: a's errors). `settle` takes what is left when the program ends, the shutdown loop reads them too, and a file that could not be written is said when the job ends, as for output.

`start_with_environment` takes the standard error to give (None: the usual, unchanged for terminals and panes).

**The startup flag `ERROR_ELSEWHERE` (TheKernel's `abi::startup`, bit 11).** A program's runtime wrote standard error as it writes to a screen (`write_to_display`): copied to the kernel's log, and *dropped* after a second without room - right for a screen, wrong for a file ("text for a file must not be dropped", `SCREEN`'s own rule), and libc's `isatty(2)` said yes. Without a flag the program cannot know. So the shell sets `ERROR_ELSEWHERE` when it gives a redirected standard error; init passes it on (it is in init's list of allowed bits; no handle); `taaj::write_error` then writes a stream as `write` does for an output that is not the screen (waits, never drops, no log copy, a reader gone is an error and not the program's end); `taaj::error_is_screen` says which; libc's `isatty(2)` and its terminal (`tcgetattr`, the size) do not take a file for a terminal. It is handed on: `Given::inherited` (taaj's start) and libc's `posix_spawn` (its own errors, or its output for `2>&1`) set it when theirs is elsewhere.

**Builtins and the language's complaints.** `Redirection` has `errors` beside `output`, set, carried and put back by `redirected`/`restore` as the output is. `Keyboard::write_bytes(2)` - a builtin's complaint, the language's own (`cd: /x: no such file`) - goes there (`write_errors`). The shell's *own* messages ("unknown command", "cat exited with code 1") are the shell's, not the command's, and stay on the screen. `Sink::Screen` is new: `>&2` where an outer redirection sent the output to a file (`{ echo x >&2; } > f`) must say "the screen" where no sink meant "carried in".

**Here-documents.** The text becomes `Supply::Memory`: the shell sends it down the program's input channel from memory, as it sends an own command's output to the program after a `|` (`feed`). No temporary file in /tmp: nothing to clean up, nothing another program can read, no file service needed. A builtin reads it the same way (`read v << E`).

**Refused, rather than half done:** errors kept in memory while the output goes elsewhere (`x=$(ls 2>&1 > f)`): the errors would be kept where nothing reads them (`MEMORY_ERRORS`); `exec 2> f` (this shell's own errors stay the screen, as `exec > f` already was).

## Bugs

1. **A failed start leaked the standard error handle (found in review).** *Evidence:* `start_with_environment`'s three early failures (arguments too long; arguments and environment too long; services not given) closed `[image, stdout, stdin]` and not `stderr`, a copy of the screen's channel made just before (`delegate`). *Cause:* `stderr` was added to the later failure (`no channel for init's answer`) only. *Fix:* all four close it; with this entry it can also be a redirection's channel, which would have left the file's channel open. *Proof:* the code, and no change in the `ps` channel counts in boot64-test (Tests).
2. **A redirected standard error would have lost text and been called a terminal (found in review, before any boot).** *Evidence:* `taaj::write_error` sends with `write_to_display`, which gives up after `PATIENCE` (1 s) and then drops every write until one goes (`STALLED`), and copies to the log; libc's `isatty` answered 0 ("is a terminal") for descriptor 2 always; `terminal()` used standard error as the terminal when the output was not the screen. *Cause:* standard error had always been the screen (entry 37: "for now it is always the screen"). *Fix:* `ERROR_ELSEWHERE` (Design). *Proof:* the boot lines below write programs' errors to files and into `$(...)` and pipes.
3. **`status_of`'s comment was on `line_text`.** The doc comment for `$?` sat above `line_text`'s own; moved back while `line_text` changed.

## Tests

### Host
- `lineedit`'s `redirect::tests` (7): nothing changes nothing; `2>`/`2>>`; order (`> f 2>&1`, `2>&1 > f`, `>&2`, `2> e >&2`, `2>&1 1>&2`); self-copies; the last input counts; every file made in order; every other descriptor and kind refused by name.
- `lineedit/tests/redirect_sh.rs` (8): lines parsed and expanded by `sh.rs` itself (a system that runs nothing and keeps what it is handed), then resolved as the shell does: `2> err`, `2>>log`, the four orders, a builtin's (`echo oops >&2`, `cd /nowhere 2>/dev/null`), an expanded file name (`2> $NAME.txt`), here-documents expanded, not expanded with `'END'` and `"END"`, `<<-` taking tabs off, a here-document with `2>&1 >out`, and the refusals.
- Hand mutations of `redirect.rs`, each caught: a copy taking its own target (3 unit, 7 sh failures), files made only for `>>` (5, 3), a here-document on any descriptor (3, 0), self-copies of any descriptor (3, 0), the two slots swapped (7, 11), the first input winning (3, 0).
- `cd lineedit && cargo test`: 79 + 72 + 68 passed.

### Boots (KVM, 2026-12-25, one at a time under the test lock)
- `make boot64-test`: **passed** (its smp64 part, then the typed session, ~18 min with the lock's wait for the others). Every REDIRECT_KEYS line as expected in `build/serial64.log`: `errs cat: nofile4: no such file or directory` (and that error *not* on the screen or in the log before it - it went to err4 only, as a stream: ERROR_ELSEWHERE), `got cat: nofile5: ...`, `e6 one two`, `cat: nofile7: ...` on the screen then `o7 []`, `p10 cat: nofile10: ...`, `e8 cd: /nowhere8: no such file or directory`, the refusal of `3> x9` and then `cat: x9: no such file or directory`, the here-documents' PS2 lines (`[shell] line: "X=doc; cat <<END" - not finished, PS2 for the next`) and `hello doc`, `raw $X`, `read in here`. The rest of the session (the `ps` channel counts before and after F12's crash among them) unchanged.
- `make aarch64-keys-test`: **passed** (the same typed session on AArch64's serial terminal, where the screen is the log; the first run was stopped from outside before it ran, the second passed). The same REDIRECT_KEYS answers in `build/aarch64/keys.log`.
- `make user64`, `make user-aarch64`: no warnings.

## What is still missing

- `<<<`: not POSIX, not in `sh.rs`.
- Descriptors 3 and up, `N>&-`, `<>` at the keyboard (a program here has three standard handles and no descriptor table); `sh -c` has them.
- The shell's own commands (`write`, `rm`, `ls` as the shell's) say their complaints with `tell`, not as standard error: `rm nothere 2> e` still shows it.
- `/dev/tty` opened by a C program writes through standard error (`Open::Terminal`): with `2> FILE` it goes to the file.

## Testing note

- `make boot64-test` and `make aarch64-keys-test`: REDIRECT_KEYS (Makefile, after LANGUAGE_KEYS): a program's errors to a file (`errs cat: nofile4: no such file`), `2>&1` into `$(...)` (`got cat: nofile5: ...`), `2>>` then `>&2` (`e6 one two`), `2>&1 > out7` leaving the errors on the screen (`o7 []`), `2>&1 |` into a pipe (`p10 cat: nofile10: ...`), a builtin's complaint to a file (`e8 cd: /nowhere8: ...`), `3> x9` refused (`3> FILE: not at the keyboard`) with nothing made (`cat: x9: no such file`), a here-document expanded (`hello doc`), quoted (`raw $X`), and read by a builtin (`read in here`).
- By hand: `ls nothere 2> e; cat e`; `ls / nothere > f 2>&1; cat f` (both, in order); `ls nothere 2>&1 > f` (the error on the screen, f empty); `cat << END` with `$HOME` in it, then `<< 'END'`.
