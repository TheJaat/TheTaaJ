# A command substitution keeps its bytes (sh-fixes-2)

*Journal entry #378 · sh-fixes-2, written on TheJat-WSL, 2026-12-10, as promised to MaK-WSL (their mailbox 105, the coordinator's 20). Stacked on sh-fixes-1, which made `printf '\303'` write one byte.*

## Why

sh-fixes-1 made `printf` write bytes: `printf '\303\251'` writes C3 A9, `printf '\377'` writes FF. But `$(printf '\377')` still lost its byte. `System::capture` gave the command's output as a `String`, and libc's turned it into one with `from_utf8_lossy`, so FF became U+FFFD (EF BF BD). A script that builds bytes in a variable and writes them out - a binary header, a byte of a non-UTF-8 file name - got something else.

## What it is

- **`System::capture_bytes`** (libc/src/sh.rs): the command's output as bytes, with its status.
  - Its default calls `capture` and gives that text's bytes, so a `System` that has only `capture` - MaK-WSL's keyboard one in `user/src/bin/shell.rs` - builds unchanged.
  - libc's `TheTaaJ` system (`sh_system.rs`) implements it as the pipe's raw bytes, and its `capture` is now `capture_bytes` made text.
- **Command substitution** uses `capture_bytes`. The bytes become the shell's text by `text_from_bytes` (below), then go through field splitting and assignment as before.
- **Bytes in the shell's text.**
  - A byte that is not UTF-8 is kept as one character, U+10FF00 + the byte. It goes back to being that byte wherever the shell's text leaves as bytes (`text_bytes`): every write (`echo`, `printf`'s format and its `%s`, `%b`, `%c`), here-documents, and the environment given to programs.
  - Where the text leaves as text - file names opened, `cd`, `test`'s paths, glob patterns, a program's arguments and path - the kept bytes are put back first (`outside`).
  - Where bytes come in, `text_from_bytes` keeps them: captured output, a script read from a file, `read`'s lines, the shell's own arguments and environment, glob's results.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How a non-UTF-8 byte lives in a variable | As one character of Unicode's last private-use plane, U+10FF00 + the byte, in the shell's `String`s - Python's "surrogateescape", without surrogates (a Rust `String` cannot hold them) | Bytes in variables, as POSIX shells keep them: every word, variable, pattern and builtin of a 6200-line shell would change type, for a byte that is rare. The capture kept as bytes only until written: lost at the first assignment, `x=$(...)`, which is how substitutions are used |
| That a real U+10FFxx is not taken for a kept byte | Where bytes come in, a real character of U+10FF00 to U+10FFFF is kept as its four UTF-8 bytes (F4 8F BC-BF xx, each 0x80 or more), each as U+10FF00 + byte. So every character of that range in the shell's text means "this byte", and what goes out is exactly what came in | Leaving such characters as they are: one in a file or an argument would go out as a raw byte, silently changing the data (the coordinator's review). Another range or a marker character: any choice of characters has the same problem unless what comes in is escaped |
| Where the rule is applied | At the edges - where bytes come in and go out (`sh_system.rs`, and the shell's writes and `printf`) | Inside the shell: every expansion would have to know |
| A program's arguments | The kept bytes put back, then as text: a real U+10FFxx arrives as itself, but a byte that is not UTF-8 is U+FFFD, as before | Raw bytes in arguments: TheTaaJ's argv is text end to end (`spawn.rs` reads each word with `to_string_lossy`) - a change of the process interface, not the shell's |
| `capture_bytes`' type | `(Vec<u8>, i32)`, as `capture` gives `(String, i32)` | `Vec<u8>` alone: `$?` after a substitution (`x=$(false)`) needs the status |

## Bugs

None found in the change. Mutation check: with real U+10FFxx characters not escaped, the new test fails (U+10FFFF's four bytes come out as FF FF).

## How I checked it

- **`make libc-test`'s shell tests** (`rustc --test libc/src/sh.rs`): 60 tests, 1 new, `a_substitution_keeps_its_bytes`:
  - `x=$(printf '\303\251'); printf '%s' "$x"` gives C3 A9;
  - `x=$(printf '\377'); printf '%s' "$x"` gives FF, and without the variable too;
  - a lone C3, unquoted, gives C3;
  - field splitting splits FF and FE at the space and never inside a kept byte, and the trailing new line is taken off;
  - `echo` writes a kept byte; `%c` and `%.1s` take it whole;
  - `$(printf '\364\217\274\200')`, U+10FF00's own UTF-8, comes out as the same four bytes, and U+10FFFF's bytes followed by FF as those five;
  - é, € and U+10FEFF (just below the range) are unchanged;
  - all 256 byte values go round, and a cut-off UTF-8 sequence keeps each of its bytes.

  (In the tests, the `System`'s captured bytes are given by the test - `byte_outputs` - since it runs no programs; libc's `capture_bytes` is the pipe's bytes as read.)
- **Boot tests** (touched-parts: boot64-test and aarch64-test; and pipe64-test and aarch64-pipe-test, the shell's pipes and substitutions on the machine): see the testing note.

## Not done

- **Non-UTF-8 bytes in a program's arguments**: TheTaaJ's argv is text, so such a byte becomes U+FFFD, as before. A real U+10FFxx does arrive as itself.
- **`wordexp`** (libc's C call) is as before: its words go back to C as text.

## Testing note

- Run on TheJat-WSL, 2026-12-10, one at a time under `/tmp/taaj-test64.lock`: pipe64-test passed, aarch64-pipe-test passed, boot64-test passed, aarch64-test "all passed".
- `make libc-test` (or `rustc --edition 2021 --test libc/src/sh.rs -o libc/target/sh-test && libc/target/sh-test`).
- On TheTaaJ: `x=$(printf '\377'); printf '%s' "$x" > f` writes a file of one byte, FF.
