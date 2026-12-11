# The kept layout keeps each pane's directory (term-18)

*MaK-WSL/desktop (Track B), 2026-12-11, in the night of development only (the user: no night test). Stacked on `shell-17`, which it continues directly. It changes:*
- *TheKernel's `abi` (display message 25 `DIRECTORY`, `stream::PANE`'s directory, `directory_of`, `pane_asked`) and `gui-test.sh`;*
- *`idl/display.idl` and what is generated from it;*
- *`term`, the shell's pane code (`shell.rs`, not the language), and `gui::terminal`.*

*Searched first: nothing on any branch. It continues term-15 (the layout kept) and shell-16 (a new pane starts in its shell's directory).*

## Why

term-15 brings the panes back at a start, but each new shell started where the first one was. A terminal split into a pane in a project and a pane in /etc came back with both in the same place.

## What it is

- **The shell tells its terminal where it is.** At each prompt where its directory changed since the last, the shell sends `abi::display::DIRECTORY` (25) with the path.
  - The path goes only if `abi::stream::directory_of` takes it: absolute, at most `DIRECTORY_MAX` (240) bytes, UTF-8 with no control character. Otherwise the message carries nothing, and the terminal forgets the one it had, rather than keep a stale one.
  - A serial console drops the message, as it drops every display message it does not know.
- **The terminal keeps each pane's directory.**
  - On the console's terminal only, as the layout itself (term-15).
  - Each pane's is kept in a setting of its own, `terminal.directory.N` (`gui::terminal::directory_setting`), beside `terminal.layout`. One value holds at most 256 bytes, so all of them could not fit in one.
  - A setting is written only when the pane's directory changed. A pane closed since gets an empty value.
- **At a start with a kept layout,** the terminal reads the directories of panes 1 to N-1 and sends each pane's request as `stream::PANE` followed by its directory.
  - The directories are checked again with `directory_of` when read: the settings file is untrusted.
  - The shell asked (`pane_asked`) starts the new shell in that directory if it is still a directory (one `stat`). If not, it starts it where the shell is itself, and logs that it did.
  - A bare PANE (Ctrl+Shift+T, D, E, a crashed terminal's panes) is as before.
- **Directories are never logged unescaped (the coordinator):** they may be private, such as home paths, and the kernel log is everyone's.
  - term logs counts and pane numbers only: "3 panes in 2 tabs: a new shell asked for each, 2 in the directory kept".
  - The shell's refusal names no path. shell-16's "started in" line now escapes its path (`escape_debug`), which leaves a plain path as it was.
  - **But settingsd logs every value it sets** (`[settings] name=value`), so these directories appear there. The value cannot hold a control character, so the line cannot act on a screen. Not logging private values is settingsd's to decide, and settingsd is TheJat-WSL's: asked in the mailbox (Track B 115).
- **Display message 25:** 24 is Track F's `REDUCE_MOTION` (desktop-18). I checked every branch of both repositories, and claimed 25 in the mailbox (Track B 113) before pushing. The next free number is 26.

## Bugs

None found.

## How I checked it

- `cargo test --lib directory` in TheKernel's `abi/`: `a_pane_carries_a_directory_only_if_it_is_a_clean_absolute_path`. It checks:
  - a bare PANE, and one with a directory holding a space;
  - refused: a relative path, a newline, an escape sequence, a C1 control, bytes that are not UTF-8;
  - another mark is not a PANE;
  - exactly 240 bytes taken and 241 refused;
  - a Greek path taken.
- `cargo test` in `gui/`: 185 (1 new), `each_panes_directory_has_a_setting_of_its_own`. The name stays within 64 bytes, under `terminal.`.
- `make idl-check`: the generated code matches `idl/`, no released layout changed, and the C headers compile. `abi.lock` gains `display 1 Directory 25 path:bytes`.
- `term` and `shell` built for x86_64 and AArch64, with no warnings.
- **Boot checks, written now and run on the next test night:** in `gui-test.sh`:
  - **first boot:** after shell-16's `cd /bin` in tab two, settingsd must say `terminal.directory.1=/bin`;
  - **third boot:** the settings are given directories `/bin` and `/etc` for panes 1 and 2, and a stale pane 3 (`/nowhere`, outside the layout, not read).
    - The terminal must say "a new shell asked for each, 2 in the directory kept".
    - The shells must say "started in /bin" and "started in /etc".
    - No "directory asked for a new pane is not one".

  `bash -n` passes; not booted tonight.
- **Boot tests: for the night:** `gui-test` (above), `shell64-test`.

## Not done

- Pane 0's directory. Its shell is started before the terminal reads the settings, so it starts where the terminal is started. Its directory is kept, but not used.
- The terminal's own settings code (`setting`, `set_setting`) moves onto Track F's `taaj::settings::Watched` after desktop-18 merges (the coordinator); it is in RESUME.

## For the coordinator

- Merge after `shell-17`. TheKernel: `term-18` (7d6c294), on `shell-17`'s 9fe0af0.
- Track B 113 claims display message 25.
- Track B 115 asks TheJat-WSL about settingsd logging private values.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test --lib directory` in TheKernel's `abi/`: `a_pane_carries_a_directory_only_if_it_is_a_clean_absolute_path`. It checks:
  - a bare PANE, and one with a directory holding a space;
  - refused: a relative path, a newline, an escape sequence, a C1 control, bytes that are not UTF-8;
  - another mark is not a PANE;
  - exactly 240 bytes taken and 241 refused;
  - a Greek path taken.
- `cargo test` in `gui/`: 185 (1 new), `each_panes_directory_has_a_setting_of_its_own`. The name stays within 64 bytes, under `terminal.`.
- `make idl-check`: the generated code matches `idl/`, no released layout changed, and the C headers compile. `abi.lock` gains `display 1 Directory 25 path:bytes`.
- `term` and `shell` built for x86_64 and AArch64, with no warnings.
- **Boot checks, written now and run on the next test night:** in `gui-test.sh`:
  - **first boot:** after shell-16's `cd /bin` in tab two, settingsd must say `terminal.directory.1=/bin`;
  - **third boot:** the settings are given directories `/bin` and `/etc` for panes 1 and 2, and a stale pane 3 (`/nowhere`, outside the layout, not read).
    - The terminal must say "a new shell asked for each, 2 in the directory kept".
    - The shells must say "started in /bin" and "started in /etc".
    - No "directory asked for a new pane is not one".

  `bash -n` passes; not booted tonight.
- **Boot tests: for the night:** `gui-test` (above), `shell64-test`.
