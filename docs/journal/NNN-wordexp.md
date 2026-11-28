# wordexp, and J86 done

*Journal entry #NNN · J86's last part (the `libc` lane, TheJat-VM's, run from TheJat-WSL while TheJat-VM is away). Written by day, with quick checks only. The item: "The missing headers". With `wordexp`, J86 is done.*

## What it is

**`wordexp(words, &we, flags)`** gives the fields sh would make of `words`: variables, `~`, `$((...))`, command substitution, splitting, then wildcards. `wordfree` gives them back (`wordexp.h`, `libc/src/sh_system.rs`).

- **It is libc's own shell** (`libc/src/sh.rs`), the one `sh -c` and `system` use, through its `fields_of`: the same words come out as in a script. musl and glibc start a shell for every call; here only a command substitution starts one. It runs `sh`, found as `system()` finds it, not the calling program, which isn't a shell.
- **Before expanding, the words are checked** (`wordexp_check`, in sh.rs, tested on the host):
  - `| & ; < > ( ) { }` or a new line, not quoted, gives WRDE_BADCHAR. Those of `$( )` and `$(( ))`, and the braces of `${...}` and inside it, are words' own.
  - With WRDE_NOCMD, `$( )` or backquotes give WRDE_CMDSUB.
  - A backslash at the end gives WRDE_SYNTAX.
- **The flags:**
  - WRDE_DOOFFS (`we_offs` nulls first), WRDE_APPEND (after the fields of a call before) and WRDE_REUSE (free those first).
  - **WRDE_UNDEF:** a variable used that isn't set gives WRDE_BADVAL. That is `set -u`'s rule, now in the shell: `nounset` and `fields_of_checked`. A default (`${X-word}`) is still fine. The shell doesn't offer `set -u` to scripts yet; J?-sh-words does.
  - WRDE_SHOWERR: errors are always shown.
- **The conformance disk has `/bin/sh` now** (`conformance-test.sh`, TheKernel), as a system does: popen, system and wordexp's command substitution need it.

## What libc-test found

`functional/wordexp` builds now and doesn't pass. Of what it says, beyond the missing `sh`, which is now there:

- **Gaps in the shell language itself**, older than this:
  - quotes inside `${NAME-word}` within double quotes: `"${X-\'}"` should keep the backslash, `"${X-"'"}"` should give `'`;
  - `~` in a default word;
  - `${NAME?word}` and `${NAME:?word}`;
  - a `case` inside `$( )`, whose `)` patterns the check counts as closing it;
  - very deep `$((...))`.
  
  `sh -c` and make's recipes meet the same gaps. They are **J?-sh-words**, new in the libc lane: the shell's quoting needs care and host tests of its own, not a change made in passing.
- **A lone `(` or `)`:** libc-test wants WRDE_SYNTAX. POSIX lists `(` and `)` among WRDE_BADCHAR's characters, and that is what wordexp returns.

## The merge tool, numbering a new item's name

The merge rehearsal refused this branch at first: `docs/items/era-20.md` did not merge. The branch below (J86's complex part) added a new item, `J?-quad`, whose name becomes a number at merge (J106), as an entry's NNN does. This branch adds a row and removes one right beside it. Git saw two changes in one place.

`tools/merge-main.py`, which the night test runs on such a conflict, already settled NNN that way: a base line with NNN that main has numbered is numbered the same in the base and the branch, and the file merged again. Now it does the same for a new item's name: `J?-quad` in the base, `J106` in main. The rehearsal then merged all 29 branches, J86 marked done (entry 203 there), and the two new items numbered J106 and J107. The night test uses the merging branch's own copy of the tool, so this branch brings its fix with it.

## Checked

- **`rustc --test libc/src/sh.rs`** (in `make libc-test`): 35 tests, two new.
  - `wordexp_check` passes words that only look like more (quoted `|`, `$(ls | wc)`, `$((1+(2*3)))`, `${X-{}`, `${X-"$"{A}B}`) and refuses `a|b`, `a;b`, `(a)`, `{ a; }`, a new line and more. With WRDE_NOCMD it refuses `$( )` and backquotes, but not quoted ones or `$(( ))`.
  - `fields_of_checked`: an unset variable fails it and is named; `${NO-default}` doesn't; the setting doesn't stay for the next expansion.
- **`with programs clib`:** 11 new checks, on both CPUs:
  - a variable split, quotes kept, `~`, arithmetic;
  - WRDE_DOOFFS with WRDE_APPEND, then WRDE_REUSE, then `wordfree`;
  - `|` and `;` refused; `${NAME}` and a quoted `|` are words;
  - WRDE_NOCMD, WRDE_UNDEF, and a quote left open;
  - a wildcard over files made for it;
  - a command substitution, which really starts `/bin/sh`.
- **The boot tests now start clib `with programs`:** the files as before, and the right to start programs. clib asks whether it may start one first: started `with files`, as the TCC test does, it says `wordexp's command substitution not checked: this program may not start programs` and passes the rest.
- **`boot64-test` and `aarch64-keys-test`:** `library: 212 checks, all passed`.
- **`make conformance64-test` and `make aarch64-conformance-test`:** 296 of 419 (70.6%) and 291 (69.5%), from 294 and 289. `api/wordexp` builds; `regression/execle-env` passes now that `/bin/sh` is there. `functional/wordexp` builds and fails, as above. Nothing that passed before fails; the baselines are updated.
- **`make unsafe-check`.**
- The full `make test64` is for the night.

## Testing note

| Do | You should see |
|---|---|
| `with programs clib` | `library: 212 checks, all passed` |
| `with files clib` | the same, after `clib: wordexp's command substitution not checked: ...` |
| A C program: `wordexp("a $HOME '$x' *.c", &we, 0)` | `a`, your home directory, `$x`, the .c files |
| `wordexp("a | b", &we, 0)` | WRDE_BADCHAR |

Automated: `make libc-test` (in `make kernel64-test`); clib in `boot64-test` and `aarch64-keys-test`; `make conformance64-test` and `make aarch64-conformance-test` (all part of `make test64`).
