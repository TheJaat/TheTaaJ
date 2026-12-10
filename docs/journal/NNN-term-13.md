# The terminal's zoom kept for the next start (term-13)

*MaK-WSL/desktop (Track B), 2026-12-10. term-2's "Not done" (the zoom kept across a restart, a setting). Stacked on `shell-14` (by merge, never rebased). Changes:*
- *`gui::terminal`: the setting's reader;*
- *`term.rs`, and `term.service`'s names;*
- *`settingsd.rs`: its file written whole or not at all;*
- *gui-test's checks (TheKernel).*

*Searched first: `git log --all -S'terminal.zoom'`, the settings commits since 2026-12-05 and `docs/items`. There was no earlier work on a terminal setting. K150's settings service (`settingsd`, `/etc/settings`) is the one place for settings, so the zoom goes there rather than in a file of the terminal's own.*

## Why

Ctrl+= (K272) zoomed the terminal, but a terminal started again came up in the bitmap font. A restart after a crash kept the text (init's memory) but not the zoom.

## What it is

- **`terminal.zoom`**, in the machine's settings:
  - the value is `bitmap`, or DejaVu Sans Mono's size in pixels per em;
  - each zoom key that changes the face sends it to settingsd (`settings.change`, now in the terminal's names);
  - the terminal does not wait for the answer.
- **Read as the terminal starts**, before the grid is laid out, so the first screen is already the right size:
  - it waits at most a quarter of a second (`SETTING_WAIT`, from `abi::TICKS_PER_SECOND`), because settingsd may still be reading its file;
  - past that it starts in the bitmap font and says so.
- **Untrusted** (the coordinator's condition). The file is anyone's who can change settings, or a disk's after a crash. `gui::terminal::read_zoom` takes any text and never panics:
  - `bitmap`, or a size between `ZOOM_SIZES`' ends: kept as it is. A size between the steps (13) is kept too, and Ctrl+plus goes on from it.
  - A size past the ends: clamped to 10 or 48, and logged (`[term] zoom: terminal.zoom=99 is past the sizes there are: 48`). Digits too many for a `u32` count as past the top.
  - Anything else (`""`, `-3`, `20px`, `0x14`, `Bitmap`, `20.5`, escape sequences): refused, the bitmap font used, and logged with the value escaped (`{:?}`), since it is the file's text, not ours.
  - No setting at all is the default, quietly.
  - An unanswered request is logged, and the bitmap font used.
- **Written whole or not at all** (the coordinator's condition). settingsd wrote `/etc/settings` in place; now `save` does this:
  1. it writes `/etc/settings.new`;
  2. it checks the whole length was written;
  3. it renames the new file over the old one. A rename replaces a file in one commit (TaajFS version 6, as POSIX does).
  - A failed write or rename removes the new file, and is logged with why.
  - A crash between the steps leaves the old settings whole, and the stale `.new` is written over next time.
  - This is for every setting, not only the zoom.

| What | Chosen | Not chosen |
|---|---|---|
| Where | The machine's settings (K150) | A file of the terminal's own: a second place for settings, and the terminal has only read-only files (for the fonts) |
| The panes' split sizes | Not kept | They exist only with their panes. A terminal started again has one pane; the panes, and their shares, are kept only through a crash (term-4, term-11). Keeping the layout itself would mean starting a shell per pane: a later step |
| Waiting for settingsd's answer on a zoom key | No | A slow disk would stall the keys |

## Bugs

None found in this branch. One stale comment seen, not mine to change (told to TheJat-WSL in mailbox 88): `taaj::files::Files::rename`'s doc says "Refused if `to` already names something", but since TaajFS version 6 (entry 101) a file replaces a file, as `fscheck` checks ("a file replaces a file"). Left for the files lane, and mentioned to the coordinator.

## How I checked it

- `cargo test` in `gui/`: 170 (1 new), `a_kept_zoom_is_read_whatever_the_file_holds`:
  - `bitmap`, 10, 13, 20, 48 kept;
  - 0, 9, 49 and a 23-digit number clamped;
  - eleven bad values refused (empty, blank, signs, units, hex, case, a fraction, an escape sequence, non-ASCII);
  - every face written reads back as itself;
  - every kept or clamped size makes a place of 1 to 160 x 1 to 60 cells.
- The write's whole-or-nothing rests on TaajFS's host tests, which are not changed here:
  - `a_rename_replaces_what_unix_lets_it` (a file over a file in one commit: "the name was never missing");
  - `a_power_cut_at_any_write_leaves_old_or_new_state` and `a_power_cut_during_a_move_leaves_it_in_one_place`.
  - settingsd's own sequence (write, check, rename, remove on failure) runs only on TheTaaJ, so it has no host test; tonight's gui-test checks it.
- term and settingsd build for x86_64 and AArch64.
- Boot checks added to `gui-test.sh` (TheKernel):
  - after Ctrl+=, `[settings] terminal.zoom=20`;
  - after Ctrl+0, `[settings] terminal.zoom=bitmap`;
  - no `[settings] could not write`.
- **Boot tests: for the night:** `gui64-test` and `aarch64-gui-test`. `boot64-test` too, which sets `time.zone` through the new `save`.

## Not done

- The panes' layout kept across a deliberate restart (see the table).
- A start in a kept vector face that the screen cannot fit: `zoomed` already keeps at least one cell, so it shows, however small.

## For the coordinator

- **Merges after TheJat-WSL's yes** (as `power-events-1`). settingsd is the `services` lane's (Era 23, K150), and the whole-or-nothing write changes it for every setting. Asked in mailbox 88. If their answer is no, or a different way, follow it before merging.
- Merge after `shell-14`. TheKernel's commit (gui-test) first.

## Testing note

Copied from this entry's "How I checked it" above, so that `docs/testing-notes.md` has it:

- `cargo test` in `gui/`: 170 (1 new), `a_kept_zoom_is_read_whatever_the_file_holds`:
  - `bitmap`, 10, 13, 20, 48 kept;
  - 0, 9, 49 and a 23-digit number clamped;
  - eleven bad values refused (empty, blank, signs, units, hex, case, a fraction, an escape sequence, non-ASCII);
  - every face written reads back as itself;
  - every kept or clamped size makes a place of 1 to 160 x 1 to 60 cells.
- The write's whole-or-nothing rests on TaajFS's host tests, which are not changed here:
  - `a_rename_replaces_what_unix_lets_it` (a file over a file in one commit: "the name was never missing");
  - `a_power_cut_at_any_write_leaves_old_or_new_state` and `a_power_cut_during_a_move_leaves_it_in_one_place`.
  - settingsd's own sequence (write, check, rename, remove on failure) runs only on TheTaaJ, so it has no host test; tonight's gui-test checks it.
- term and settingsd build for x86_64 and AArch64.
- Boot checks added to `gui-test.sh` (TheKernel):
  - after Ctrl+=, `[settings] terminal.zoom=20`;
  - after Ctrl+0, `[settings] terminal.zoom=bitmap`;
  - no `[settings] could not write`.
- **Boot tests: for the night:** `gui64-test` and `aarch64-gui-test`. `boot64-test` too, which sets `time.zone` through the new `save`.
