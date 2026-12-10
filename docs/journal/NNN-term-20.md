# A kept layout's first pane starts in its directory too (term-20)

*Journal entry #NNN · MaK-WSL/desktop (Track B of the MaK-WSL/sched session), 2026-12-11. On `term-19`, the top of my stack. Boot tests: for the night.*

## Why

From term-18's "Not done", the most visible of my journals' leftovers (the coordinator: work through them, most user-visible first).

A terminal started on purpose puts back its kept layout (term-15), and since term-18 each new pane's shell starts in the directory it was in. The first pane's shell did not: init starts it before the terminal reads its settings. So after a restart the first pane, usually the one with the keys, was at `/`, though its directory had been kept.

## What it is

- **`abi::stream::START_IN`** (`\0start-in\0` and a directory) and `start_in()`. It is a mark on the shell's keys, like LAUNCH and PANE, never typed. The directory is checked by `directory_of`, as PANE's is. Host-tested in abi.
- **`term`:** when it puts back a kept layout with a directory for pane 0, it sends START_IN to the first shell first, before asking for the other panes. A pane with no directory of its own then starts there too. It logs `the first pane's shell told its kept directory`.
- **`shell`:**
  - It takes START_IN only before it has run any line (`ran_a_line`). After one, the user is somewhere on purpose, and it stays, said in the log.
  - It changes directory as `cd` does, and logs the directory escaped: `[shell] started in /docs, the terminal's kept directory`.
  - If nothing has been typed on the prompt yet, it draws the prompt again with the new directory (`\r`, erase the line, the prompt). Otherwise the next prompt shows it.
- **No typing can make a mark** (the coordinator's check). START_IN, like LAUNCH, PANE and OPEN, travels in band, on the shell's keys. The line discipline is the only way typed and pasted bytes reach a shell, in `term` and in the `serial` driver alike. What it already did:
  - a paste drops every control byte, NUL included;
  - a canonical line drops control keys;
  - a raw key is sent as it came.

  That last case let one key of several bytes starting with a zero byte through, for instance text from an input method or a driver. Such a key is now dropped (`Discipline::key`). A lone zero byte (Ctrl+Space) is still a key.
- **`lineedit`:** `Editor::is_blank`.
- **`docs/terminal.md`:** the sentence saying a layout put back "starts its shells at `/`" (out of date since term-18) says what happens now.

## Bugs

### 1. A raw key could carry a mark's form

- **Evidence:** the new test `no_typing_or_paste_can_make_a_mark` failed without the fix: the raw key `\0start-in\0/etc` was sent as it was.
- **Cause:** in a raw mode the discipline sends a key's bytes unchanged. Keys from the keyboard never begin with a zero byte followed by more, but nothing stopped one that did.
- **Fix:** such a key is dropped and counted.
- **Proof:** the test passes. It sends the four marks, in three modes, as one key, a byte at a time, and pasted plainly and bracketed, and no sent piece has a mark's form (only the discipline's own LITERAL).

Otherwise, this item was left not done by term-18.

## How I checked it

- `cargo test` in `input/`: 98, `no_typing_or_paste_can_make_a_mark` new.
- `cargo test` in `kernel/abi`: `directory_tests`, with START_IN's four cases.
- `cargo test` in `lineedit/`: 49 + 62, as before.
- `shell` and `term` built for x86_64 and AArch64, with no warnings.
- **Boot check, written now and run on the next test night** (`gui-test`'s third boot):
  - `terminal.directory.0=/docs` is added to the kept settings;
  - the log must say `the first pane's shell told its kept directory` and `[shell] started in /docs, the terminal's kept directory`.
- Boot tests: for the night (`gui-test`, `boot64-test`).

## Not done

- **A terminal restarted after a crash** still does not move its first shell: that shell is the one that ran before the crash, already where the user left it.

## For the coordinator

- Merge after `term-19`. TheKernel: `term-20` (abi and gui-test), on term-19's kernel.
- `term-18-private`'s gui-test change is on the same script: `git merge-tree` of the two kernels is clean.

## Testing note

- `cargo test` in `input/`: 98, `no_typing_or_paste_can_make_a_mark` new.
- `cargo test` in `kernel/abi`: `directory_tests`, with START_IN's four cases.
- `cargo test` in `lineedit/`: 49 + 62, as before.
- `shell` and `term` built for x86_64 and AArch64, with no warnings.
- **Boot check, written now and run on the next test night** (`gui-test`'s third boot):
  - `terminal.directory.0=/docs` is added to the kept settings;
  - the log must say `the first pane's shell told its kept directory` and `[shell] started in /docs, the terminal's kept directory`.
- Boot tests: for the night (`gui-test`, `boot64-test`).
