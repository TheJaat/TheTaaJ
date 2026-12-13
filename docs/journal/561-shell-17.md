# The `history` command (shell-17)

*MaK-WSL/desktop (Track B), 2026-12-11, in the night of development only (the user: no night test). Stacked on `edit-5` (by merge, never rebased). It changes `lineedit` (the listing and the clearing), TheKernel's `power-test.sh` (a boot check of `history -c`), the shell's own commands (`user/src/bin/shell.rs`, not the language: `sh.rs` is TheJat-WSL's) and `docs/using-taaj.md`. Searched first: no history command on any branch.*

## Why

The shell keeps what was typed (J83, `.sh_history`), and Up walks it. There was no way to see it at once, to find an old line, or to forget a line typed by mistake, such as a password at the prompt.

## What it is

- **`history`** lists the lines, numbered from 1, oldest first.
  - `history N` lists the last N.
  - `history TEXT` lists the lines holding TEXT; several words are one text. `history -- TEXT` takes TEXT as text even if it is a number or `-c`.
  - Any other option is refused with the usage.
- **Shown safely:** the lines are what was typed or pasted. A pasted line end or tab shows as the editor shows them (↵, ⇥), and any other control character as `?`. Listing a line never moves the cursor or clears the screen.
- **`history -c`** forgets the lines here: those read at the start and those typed since. It also **removes `.sh_history` at once**, not at the next save (the coordinator's change): whoever clears it wants it gone now, and a crash before `exit` would have kept it.
  - It is one remove request, so it is whole or nothing: the file is there as it was, or gone. A missing file counts as removed.
  - If the remove fails, the shell says so and names the file.
- **Not cleared elsewhere:** another terminal's shell still holds what it read, and saves its own lines at its `exit`.
- **No `!N`:** recalling a line by number would change the language (`sh.rs`).

## Bugs

None found.

## How I checked it

- `cargo test --lib` in `lineedit/`: 48 (1 new), `history_lists_numbers_finds_and_clears`. It checks:
  - the arguments: none, a number, a number too big (the whole history), `-c`, two words as one text, `--` before `-c` and before a number, an unknown option refused, a lone `-` as text;
  - the listing: four lines numbered 1-4, the pasted two-line entry shown as `a↵b`, the last 2, the last 0, those holding `c`;
  - an escape sequence and a C1 control shown as `?`;
  - after the clear: nothing listed, Up finds nothing, nothing left to save.
- `shell` built for x86_64 and AArch64, with no warnings.
- **A boot check, written now and run on the next test night:** `power-test.sh`'s pc-off machine (the one booted with a kept test disk) does four things first:
  - it writes `/.sh_history` holding `typed-by-mistake`, as an earlier session would have left it;
  - it types `history -c`;
  - then the existing steps run, ending in `poweroff`;
  - afterwards the script checks that the shell said `history: forgotten, and the file removed`, and that the `.sh_history` read from the disk holds neither `typed-by-mistake` nor `history -c`.

  The existing check that `write saved before-off` is in the history still holds: the line was typed after the clear. (`bash -n` passes; not booted tonight.)
- **Boot tests: for the night:** `power-test` (the new check above), `shell64-test`.

## Not done

- Overwriting the removed file's blocks on the disk is TaajFS's work (TheJat-WSL's lane), not the shell's.

## For the coordinator

- Merge after `edit-5`. TheKernel: `shell-17` (9fe0af0), on `edit-4`'s 9500a88.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test --lib` in `lineedit/`: 48 (1 new), `history_lists_numbers_finds_and_clears`. It checks:
  - the arguments: none, a number, a number too big (the whole history), `-c`, two words as one text, `--` before `-c` and before a number, an unknown option refused, a lone `-` as text;
  - the listing: four lines numbered 1-4, the pasted two-line entry shown as `a↵b`, the last 2, the last 0, those holding `c`;
  - an escape sequence and a C1 control shown as `?`;
  - after the clear: nothing listed, Up finds nothing, nothing left to save.
- `shell` built for x86_64 and AArch64, with no warnings.
- **A boot check, written now and run on the next test night:** `power-test.sh`'s pc-off machine (the one booted with a kept test disk) does four things first:
  - it writes `/.sh_history` holding `typed-by-mistake`, as an earlier session would have left it;
  - it types `history -c`;
  - then the existing steps run, ending in `poweroff`;
  - afterwards the script checks that the shell said `history: forgotten, and the file removed`, and that the `.sh_history` read from the disk holds neither `typed-by-mistake` nor `history -c`.

  The existing check that `write saved before-off` is in the history still holds: the line was typed after the clear. (`bash -n` passes; not booted tonight.)
- **Boot tests: for the night:** `power-test` (the new check above), `shell64-test`.
