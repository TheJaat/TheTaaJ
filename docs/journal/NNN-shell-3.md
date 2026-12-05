# A pager, and help a command at a time (J48)

*Journal entry #NNN · MaK-WSL/sched, 2026-12-04. Branch `shell-3`, after `shell-2` (J85, whose raw mode the pager stands on). Item J48 of `docs/items/thejat-vm.md` (J91's last part).*

## Why

`help` had grown to 52 lines: on a 31-row screen its top scrolled away before it could be read - the item's note, "`help` is at the screen's limit". And there was no way to read a file longer than the screen but `cat` and the scroll-back.

## What changed

Two answers, as the item asks:

- **`help` lists the names** - every command, and the language's words (`if`, `|`, `&&`, `$?` ...), as many to a row as the terminal is wide - **and `help NAME` shows what there is on NAME** (`help disk`: its five forms). The text is the old one, cut into a table of entries (`HELP` in `shell.rs`), each found by its names. An unknown name: "help: nothing on NAME", status 1, as bash's `help` fails.
- **`less FILE`** (`libc/programs/less.c`, on every disk with C programs): a file a screen at a time - Space, f, PgDn on; b, PgUp back; Enter, j, Down a line on; k, Up a line back; g, Home the start; G, End the end; `/TEXT` Enter the next line with TEXT, `n` and `N` the next and the one before; `h` the keys; q or Ctrl+C done. It sets the terminal raw (J85: no ICANON, ECHO or ISIG) and puts it back.

Neither of TheTaaJ's terminals moves the cursor by escape sequences, so `less` draws each screen whole after a form feed (which clears `term`'s screen), breaks long lines itself a column short of the width (never left to the terminal's wrapping, so it knows how many rows each line takes), and edits the search on the status line with Backspace, as the line editor does. Where nobody can page - standard output not the terminal, or standard input not the keyboard (keys come only through standard input here; there is no `/dev/tty`) - it copies the text out whole, as `more` does; so `COMMAND | less` prints everything.

## How I checked it

On the host first: `less.c` built for Linux with AddressSanitizer and UndefinedBehaviorSanitizer, driven in a pseudo-terminal by a script (10 rows, 40 columns) - each key and the status line after it: Space twice (lines 10-18, 19-27 of 300), b, Enter, k, G ("lines 292-300 of 300 (END)"), g, `/150` Enter ("lines 150-158"), n and N ("not found below", "above"), h, an unknown key, q - exit 0, no sanitizer report. An empty file ("empty (END)"), a tab and a control code (shown as eight columns and "^A"), a file without a last "\n", a 500-character line on 12 columns (broken into rows of 11, the screen's first line cut at its foot), output into a pipe (the file copied), standard input a pipe (copied), a missing file (exit 1), a bad option (usage, exit 2).

On MaK-WSL, under the test lock:

| Test | Result |
|---|---|
| `make user64`, `user-aarch64`, `unsafe-check` | built for both CPUs, no warnings |
| `boot64-test` | failed the first time (bug 1); passed after its fix: "less: long: lines 1-30 of 300", "lines 150-179" after `/150`, "lines 271-300 of 300 (END)" after G; `help less` and `help nosuch` as expected |
| `aarch64-tcc-test` | passed: `less.c` built by tcc on AArch64 |
| `make test64` | **all passed** (136 parts) |

## Bugs

1. **`less long` was refused the file.**
   - **Evidence:** the first `boot64-test`: "no output matching "less: long: lines 1-[0-9]+ of 300""; the log has "less: long: this program was not given that (the files, or a port below 1024)".
   - **Cause:** a program started at the keyboard is given the files only if its manifest says so (K105, `user/manifests/NAME.manifest`), and `less` had none.
   - **Fix:** `user/manifests/less.manifest`: the files through the read-only channel, as `cat`'s - a pager only reads.
   - **Proof:** the second `boot64-test` passed, with the three status lines.

## What is still missing

- `COMMAND | less` cannot page: keys come to a program only through its standard input, which is the pipe. A terminal device a program can open beside its input (`/dev/tty`) - with K44's pseudo-terminals - would let it.
- Wide characters (CJK) are counted as one column: a line of them is broken late, and may wrap on the terminal.
- No `-N` (line numbers), `-S` (chopped lines), several files, or a search backwards with `?`.

## Found by the night test (2026-12-05)

Not this branch's code: the night runner's tree lost the host's LLVM 23.

- **Evidence:** `shell-3`'s first try stopped after 1 second. `make test64` began building LLVM 23 for the host again, and `CMake Error: The source directory ".../host-tools/llvm-project-23.1.5.src/llvm" does not appear to contain CMakeLists.txt`. The LLVM built 25 minutes before, for `shell-2`'s run, was gone, and so were most of `host-tools/`'s files.
- **Cause:** llvm-23b (entry 340) put `/host-tools/` in main's `.gitignore`. None of the nine branches left in the queue have that line: they were cut before it. Before each branch, the runner checks it out and runs `git clean -fdq`. With the branch's `.gitignore`, `host-tools/` was untracked, not ignored, so it was deleted. Every older branch would have cost a new LLVM build.
- **Fix (this machine, no commit):** `/host-tools/` in the night tree's `info/exclude`, which `git clean` obeys too. It is the shared `.git/info/exclude` of `~/projects/TheTaaJ`'s worktrees. A scratch repository showed `git clean -fdq` keeping an excluded file. LLVM 23 was built again, once. For the runner (`ci`'s): `git clean` could keep `host-tools/` whatever the branch says.
- **Proof:** this branch's next try, and the branches after it, find LLVM 23 built.

## Testing note

- `less`, on every disk with C programs (C_PROGRAMS, not C_TOOLS: the tools are compared with the host's, and a pager has no host twin to compare with): `boot64-test`'s LESS_KEYS page `long`, search "150", go to the end and quit, each key once the screen before it is drawn (`see:`); the expectations are the three status lines.
- `help less` and `help nosuch` (EDIT_KEYS): the entry's first line, and "help: nothing on nosuch - help lists the names".
