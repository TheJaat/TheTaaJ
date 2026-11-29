# The shell's words: braces, ${NAME?word}, and set -u

*Journal entry #221 · the shell-words item's first part (the `libc` lane, run from TheJat-WSL). Written by day, with quick checks only. The item, new with J86's wordexp: "The shell's words as POSIX has them", the gaps libc-test's `functional/wordexp` found in libc's shell (`libc/src/sh.rs`). `sh -c`, `system`, make's recipes and `wordexp` all read words with it.*

## What was wrong, and is now as POSIX has it

- **Quotes inside `${NAME-word}` within double quotes.** The word is as if in double quotes:
  - a `"` in it starts a quoted string of its own, as bash and dash read it: `"${X-"'"}"` is `'` (it was `"'"`);
  - a backslash keeps its meaning only before `$`, `` ` ``, `"`, `\` and `}`, and is itself before anything else: `"${X-\'}"` is `\'` (it was `'`), and `"${X-\}}"` is `}`.
- **`~` starting a default word**, outside quotes, is `$HOME`: `${X-~/src}` is `/home/src`. Inside quotes it stays a `~`.
- **`${NAME?word}` and `${NAME:?word}`:** NAME's value if set (and, with the colon, not empty). If not, `sh: NAME: word` (or POSIX's own words, when there is no word) on standard error, and the expansion fails. A script then ends with status 2, before the command runs, as any failed expansion already ended it. They were refused, as "not in this shell yet".
- **`set -u`** (and `sh -u`): a variable used that isn't set (its value, its length, or a part of it) is an error, `sh: NAME: parameter not set`, which ends the script the same way. `${NAME-default}` is what defaults are for, and still works. `$-` says `u`; `set +u` takes it back. J86 had put the rule in for `wordexp`'s WRDE_UNDEF, where it is reported and not printed, as glibc does.

## Checked

- **`rustc --test libc/src/sh.rs`** (in `make libc-test`): 37 tests, two new.
  - `words_inside_braces_as_posix_has_them`: each case above; `${CC?unset}` with CC set is its value; `${NO?not here}` fails, naming NO, with its message on standard error; in a script, `echo before; echo ${NO?gone} never; echo after` prints `before` only and ends with 2.
  - `set_u_ends_a_script_at_a_variable_not_set`: `set -u; echo $- ${NO-ok}; echo $CC; echo $NO; echo never` prints `u ok` and `tcc`, says `sh: NO: parameter not set` and ends with 2; `set +u` takes it back; `set -eux` makes `$-` `eux`.
  - The test that listed what this shell refuses no longer lists `${NAME?message}`.
- **`boot64-test` and `aarch64-keys-test`:** the shell runs `sh -c`, `system` and clib's `wordexp` checks.
- **`make64-test`:** make's recipes, every one run by this shell.
- **`make conformance64-test` and `make aarch64-conformance-test`:** every result as before (70.6% and 69.5%). `functional/wordexp` still fails, with 82 complaints where it had 123. The rest are the two below; `printf`, which the conformance disk doesn't have and this shell doesn't build in; `$'...'` quoting; and a lone `(`, which POSIX calls WRDE_BADCHAR and the test WRDE_SYNTAX.
- **`make unsafe-check`.**
- The full `make test64` is for the night.

## The item's number

The item came with J86's wordexp, named until its merge gives it a number, as new items are. This branch is stacked on that one and doesn't write the name: the merge tool would take it for another new item and number it twice. Its row in era-20.md is left as it is, and this entry is where its first part is told. The row should say "First part done (entry 221)", where 221 is this entry's number, once both are merged.

## Not done

The item stays open for:

- `wordexp`'s check counts a `case` pattern's `)` inside `$( )` as closing it, so `$(case $A in a) ...; esac)` is refused as a bad character;
- very deep `$((...))`.

## Testing note

| Do | You should see |
|---|---|
| `sh -c 'set -u; echo $NOPE'` | `sh: NOPE: parameter not set`, status 2 |
| `sh -c 'echo ${NOPE?no such}; echo never'` | `sh: NOPE: no such`, and nothing else |
| `sh -c 'echo "${NOPE-\'}"'` | `\'` |

Automated: `make libc-test` (in `make kernel64-test`); `boot64-test`, `aarch64-keys-test` and `make64-test` (all part of `make test64`).
