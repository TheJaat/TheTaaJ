# The everyday tools: grep, find, diff, sort, head, tail; cp -r, rm -r

*Journal entry #234 · J47, the `libc` lane (TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by night, with quick checks only. The item: "`cp -r`, `rm -r`, `mv`/`cp` with many names, `find`, `grep`, `diff`, `wc`, `sort`, `head`, `tail`". Stacked on J69 (change notification), beside whose test its own goes in the Makefile.*

## Why

TheTaaJ could list, copy one file, move and remove, and run C programs, but not look inside files or find them: no `grep`, no `find`, no `diff`, no `sort`. Everyday work at its shell, and every build script and Makefile brought from elsewhere, uses them.

## What it is

**Six C programs** in `libc/programs`, against this C library, in standard C and POSIX only. They are on every disk, in `/bin`, beside the others (`C_TOOLS` in `C_PROGRAMS`):

| Tool | What it does |
|---|---|
| `head` | the first lines (`-n`) or bytes (`-c`); several files, each after `==> FILE <==` |
| `tail` | the last lines or bytes, or from one on (`-n +N`, `-c +N`) |
| `sort` | byte order, `-n` (signs, decimals, any length, compared as digits), `-r`, `-u` (the first of equal keys, in input order), `-f`, `-t`, `-k` with one key; equal keys put in byte order of the whole line, as GNU's |
| `grep` | basic and extended regular expressions (the C library's regcomp, musl's TRE on TheTaaJ), `-F`, `-i`, `-v`, `-x`, `-c`, `-l`, `-n`, `-q`, `-s`, several `-e`; exit status 0, 1, 2 |
| `find` | `-name`, `-path`, `-type`, `-newer`, `-size`, `-empty`, `-print`, `-prune`, `-exec … ;` (by `posix_spawn`: TheTaaJ has no `fork`), `!`, `-a`, `-o`, `( )`, and GNU's `-maxdepth` and `-mindepth` |
| `diff` | the fewest lines to remove and add (Myers' algorithm, as GNU's), printed as POSIX's default or, with `-u`, unified, which `patch` reads; "\ No newline at end of file" |

**`cp`, `rm` and `mv`** (Rust, the shell's file programs):
- `cp -r` copies a directory and all in it, and refuses to copy one into itself;
- `rm -r` removes a directory with all in it, deepest first; `rm -f` says nothing of a name not there;
- `cp` and `mv` take several names and a directory.

**`getline` and `getdelim` in the C library.** TheTaaJ's stdio had neither (POSIX 2008); the tools read with them. A line of any length, into a buffer made or grown with realloc. `ssize_t` is in `stdio.h` too now, as POSIX says.

## How they are held to what they should do

**`make tools-check`**, new, a part of `make test64` beside `kernel64-test`. Each tool is built for the host from the same file, and the same command on the same input is run through it and through GNU's: the same bytes out and the same exit status, in the C locale, 199 cases. The edge cases are the ones such tools get wrong: no new line at the end, an empty file, counts past the end, `+0`, negative numbers and zeros and decimals, blanks before a key, equal keys, a pattern of several lines, a missing file with and without `-s`, `find`'s operators and `-prune`.

`diff` is held differently. Two shortest edits can differ, and GNU's chooses by heuristics of its own. So ours must have the same exit status, remove and add exactly as many lines as GNU's, and `patch` must make the second file of the first with it, in both forms, for files that differ at the start, in the middle, at the end and everywhere, and in their last new line.

It found three mistakes in these tools, all fixed before anything else saw them:
- `sort` with no input called `qsort` with no array (the sanitizer said so);
- `sort -n -u` took `.5` and `-.5` for the same, because a zero test looked only before the point;
- `find`'s errors exited with 2 where GNU's give 1.

**`tools64-test`**, new: on both CPUs, the tools on TheTaaJ, on its test disk:
- nine commands of the C tools, each line of output in order as the host's build gives it (which `tools-check` holds to GNU's);
- `cp -r` of a tree;
- `mv` of two files into a directory;
- `rm -r` of it all;
- `find` of what is gone.

## Checked

- **`make tools-check`:** `tools-check: 199 cases, all the same as GNU's`.
- **`make tools64-test`:** both CPUs.
- **`make libc-test`:** `stdio: 134 checks, all passed`, eight new for getline and getdelim (a line of 10,000 bytes, an empty line, a last line without its new line, the end, another delimiter, a NULL buffer, EINVAL).
- The C programs (both CPUs), the ported make, tcc and libc++ build with `getline` in `stdio.h`.
- **`boot64-test`** and **`aarch64-keys-test`** (cp, mv, rm as the typed sessions use them; `mv`'s usage line is now `mv FROM... TO`), **`tcc64-test`**, **`make conformance64-test`** (every result as before, 70.6%) and **`make kernel64-test`**: pass.
- The full `make test64` is for the night.

## Not done

- **`wc`** is the Rust one from before, with its own options; J47's list has it, and it was left as it is.
- **J48** (a pager and help for each command) and **the rest of J91** (`sed`, `awk`, `tar`, `xargs`) are the next steps.
- `sort` takes one `-k`; `grep` has no `-r`; `find` no `-exec … +`. Each says so.
- `diff` keeps a step of its search for every line that differs: two big files that differ everywhere need a lot of memory.

## Testing note

| Do | You should see |
|---|---|
| `make tools-check` | `tools-check: 199 cases, all the same as GNU's` |
| `make tools64-test` | `the everyday tools (x86_64): 9 commands as the host's build says, and cp -r, mv, rm -r`, and the same for aarch64 |
| In TheTaaJ's shell: `with readonly grep -n apple docs/readme` | the lines with `apple`, numbered |

Automated: `make tools-check` and `tools64-test` (part of `make test64`); `make libc-test` (getline).
