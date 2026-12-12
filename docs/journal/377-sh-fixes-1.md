# printf's octal escapes as bytes, and rename's documentation as it is (sh-fixes-1)

*Journal entry #377 · two fixes MaK-WSL found (mailbox 88 and 89), on branch `sh-fixes-1` from `sh-1`. Written on TheJat-WSL, 2026-12-10. libc's shell (`libc/src/sh.rs`, `sh_system.rs`), and two comments.*

## Why

**MaK-WSL found two things, reading sh-1:**
1. **`printf '\303\251'` wrote four bytes, not two.** The shell's `printf` turned each `\NNN` into a *character*, `char::from_u32(0o303)`, which is U+00C3. A character above 0x7F is two bytes in UTF-8, so `\303\251` came out as C3 83 C2 A9 ("Ã©"), not C3 A9 ("é"). In C, and in every shell, an octal escape is one byte. Scripts that write UTF-8, or binary, with `printf` were wrong.
2. **`Files::rename`'s documentation said "Refused if `to` already names something".** That has not been true since TaajFS version 6 (entry 101): a file replaces a file and a directory an empty one, as POSIX's rename does, and `fscheck` checks it. The volume's own `rename` said the same stale thing.

## What it is

- **`printf` builds bytes** (`Vec<u8>`):
  - `\NNN` (one to three octal digits) pushes one byte;
  - a number over 0o377 (`\777`) keeps its low eight bits, as bash and dash do (they store it in a `char`), which the comment says;
  - the format's own text and every argument go out as their UTF-8 bytes, unchanged;
  - `%b` expands its argument's escapes the same way, as bytes;
  - `%c` writes its argument's whole first character, as before;
  - a width still counts characters where the result is text, as before, and bytes where `%b` made bytes that are not.
- **`System::write_bytes(fd, bytes)`,** a new method of the trait the shell writes through:
  - its default calls `write` with the bytes as text, a byte that is not UTF-8 then becoming U+FFFD. So **MaK-WSL's keyboard `System` in `user/src/bin/shell.rs` builds unchanged and needs no edit:** for every printf whose bytes are UTF-8, it writes the same bytes as before;
  - libc's `System` (`sh_system.rs`) writes the bytes as they are, and its `write` now calls `write_bytes`;
  - the tests' Pretend records them (`out_bytes`).
- **`printf` writes through `write_bytes`.**
- **The docs:** `Files::rename` (`user/src/files.rs`) and `Volume::rename` (`taajfs/src/volume.rs`) now say what is replaced, what is refused and with which status (IsDirectory, NotDirectory, NotEmpty), and since when.

## Design decisions

| Decision | Chosen | Rejected, and why |
|---|---|---|
| Where bytes go out | A new trait method with a default | Changing `write` to take bytes: MaK-WSL's `shell.rs` (theirs) implements the trait, and would not build without an edit |
| The default for a `System` that writes text only | The bytes as text, U+FFFD for a byte that is not UTF-8 | Refusing, or dropping the bytes: the keyboard shell would lose what it writes correctly today |
| `\777` | The low eight bits, as bash and dash | An error: no shell does that, and scripts written for them would break |
| The width | Characters for text, as before; bytes only for bytes that are not text | Bytes always: `printf '%5s' é` would pad one space less than it does today |

## Bugs

1. **An octal escape was a character** (MaK-WSL, mailbox 88). Evidence: `printf '\303\251'` wrote C3 83 C2 A9. Cause: `char::from_u32` of the number, then UTF-8 of that character. Fix: one byte. Proof: `printf_writes_an_octal_escape_as_one_byte`, exactly C3 A9.
2. **A stale promise in two docs** (MaK-WSL, mailbox 89): `rename` refusing an existing `to`. Fixed in `Files::rename` and in `Volume::rename`, which said it too. The code has replaced since entry 101; `a_rename_replaces_a_file_on_a_disk` (fileserver) shows it.
3. **Not fixed, found on the way:** a command substitution, `$(printf '\303')`, still goes through text (`System::capture` returns a `String`), so a lone byte that is not UTF-8 becomes U+FFFD there. It needs `capture` to return bytes, a change to the trait MaK-WSL's shell implements too, so it is a separate ask.

## How I checked it

- **`sh.rs`'s host tests** (`rustc --test`, as `make libc-test` builds them): 59, 1 new. The new test covers:
  - `\303\251` gives exactly C3 A9;
  - `\0` gives a NUL byte, `\377` gives FF, `\101` gives "A";
  - three digits at most: `\1011` gives "A1";
  - `\777` gives FF;
  - `%b` with `\303\251`, and `%b` with a NUL inside;
  - `%s` and `%c` of "é", and the format's own "é", unchanged;
  - the width counting characters;
  - the text `out` still reading "é".
- **`make libc-test`:** all of it passed.
- **The book:** `doc-check` finds nothing new (54 problems, the same as on `sh-1`; the shifted quotes of `sh.rs` and `sh_system.rs` were refixed).
- **Boot tests,** one at a time under the lock: see the Testing note.

## Testing note

- `rustc --edition 2021 --test libc/src/sh.rs -o sh-test && ./sh-test printf`: the tests pass.
- On TheTaaJ, from `sh`: `printf '\303\251\n' | od -c` shows the two bytes of é.
