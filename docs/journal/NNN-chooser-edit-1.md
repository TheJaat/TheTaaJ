# chooser-edit-1: the editor on the file chooser (K279's rest, for `edit`)

*Journal entry #NNN · MaK-WSL/sched (Track B), 2026-12-11, for the desktop lane (Track F's chooser: see "For Track F"). Stacked on `chooser-1`. TheKernel: `chooser-edit-1` (chooser-test.sh only). Development only: boot tests for the night.*

## Why

K279 (chooser-1) gives every application one file chooser, in a process of its own, so that an application gets only the file the user picked. `paint` moved onto it in chooser-1; `edit`, `view`, `video` and `player` were left (its journal's Limits). The coordinator suggested `edit` next, with `edit FILE` kept working.

I searched every branch first: K279 is in chooser-1 and paint-1 only, and nothing had touched `edit` for it. Ctrl+O is free in `gui::text` on this stack and on the edit-8/9 stack (their Control keys: a f g l n q r s w y z), so it is handled in edit.rs, and `gui/src/text.rs` is untouched. That keeps the two stacks apart at merge.

## What it is

- **`edit` with no FILE** has no files of its own. It never asks for "files" (the file service), starts with an empty text named `untitled.txt`, and logs `a new text, no file: files through the chooser only`.
  - **Ctrl+S** asks the chooser where to save, suggesting the name (`Window::choose(true, "Save the text", NAME)`). On `Event::Chosen` it writes the file it was handed (`File::from_handle`, `write_at`) and answers `done(true)`, or `done(false)` if the write failed; the chooser then renames `NAME.saving` into place, or removes it.
  - **Ctrl+O** asks the chooser for a file to open (`"Open a text"`). The text in the file handed over is read whole (at most `FILE_MAX`, UTF-8 only) into a new editor, and the window's title becomes `edit NAME`. With unsaved changes, the first Ctrl+O only warns (`unsaved changes: ctrl+o again to drop them`), as Ctrl+Q does; any other key resets the warning.
  - **File, Save as...** (a new menu entry) always asks the chooser.
  - One request at a time: while the chooser's window is open for the editor, another Ctrl+S or Ctrl+O only says "the file chooser is open".
  - A text opened or saved through the chooser is saved through it again at every Ctrl+S. The chooser hands over a file, never a path to write to later; that is the point.
- **`edit FILE`** works as before, through "files". Its Ctrl+S now writes `FILE.saving` and renames it over FILE, as paint-1's save does. A crash at any point leaves the old text or the new one under FILE, never half of either: before, the file was written over in place. If the write or the rename fails, `FILE.saving` is removed and FILE is as it was. The log line is the same (`saved PATH: N bytes, M lines`), so edit-test and languages-test read it as before. Ctrl+O and Save as use the chooser here too; after one, the text is the chooser's, and "files" is no longer used for it.
- **The File menu:** Open..., Save, Save as..., Quit. edit-test's menu checks are on the Search menu, and languages-test's picture is taken after the menu closes, so neither changes.
- **Fonts:** with no file service, the disk's fonts (K117) cannot be read. Built-in ones are used, and the scripts only the disk has (CJK, Indic, Thai) are drawn as boxes, as for any program without files (`taaj::fonts`).
- The usage line is now `edit [FILE]`, and `docs/using-taaj.md` says so (Ctrl+O, Save as, the save beside FILE).

### The boot test (TheKernel, `chooser-test.sh`, written, not booted)

Step 6, after choosecheck's:
1. `edit &`, "hello chooser", Ctrl+S; the chooser suggests untitled.txt (choice 7), and Enter saves it.
2. " again", Ctrl+O (warned), Ctrl+O (choice 8), "untitled.txt", Enter: opened, the saved text.
3. Ctrl+Q.

It checks the log lines (`a new text, no file`; choice 7's save "Save the text" and `/untitled.txt saved`; `saved untitled.txt through the chooser: 13 bytes, 1 lines`; choice 8's open; `opened untitled.txt through the chooser: 1 lines, 13 bytes`). Then it reads the disk on the host: untitled.txt is "hello chooser", and there is no untitled.txt.saving. Every wait is on a line written once, as chooser-1's bug 3 asks: choices 7 and 8 are new numbers, and edit runs nowhere else in this test.

## Bugs

- **`edit FILE`'s save could leave half a file** (found reading `save` while moving it): `files.write` over FILE in place, so a crash mid-write left a truncated file. Fixed by the save beside it and the rename (above). No test can crash it at that moment yet; the save's log line, and edit-test's and languages-test's saves, show it still saves.
- **A name clash at the first build:** two methods named `chosen` (the menu's entry, and the chooser's answer), E0592. Renamed the second to `file_chosen`.

## How I checked it

- `edit` builds for x86_64 and AArch64 (release, `cargo build --bin edit`).
- `sh -n` on chooser-test.sh; lanes-check passes.
- The flow was read against paint's (chooser-1), which the night's chooser64-test boots: `choose`, `Event::Chosen`, `File::from_handle`, `write_at`, then `done`.
- Not run: any boot (development only); chooser64-test's step 6 is for the night.

## Not done

- `view`, `video` and `player` are still to move onto the chooser.
- **Saving over a symbolic link** with `edit FILE` now replaces the link with a file (rename over it), where writing in place wrote through it. A file's own mode and attributes do not carry over to the new file. paint-1's save has both limits too; copying the attributes first (`Files::copy_attributes`) would cover the second.
- No Save as for a path typed in the editor: Save as is always the chooser's.
- The chooser starts in the folder it last used (chooser-1's limit, until K108's homes).

## For Track F (the desktop lane's files changed here)

- `user/src/bin/edit.rs` only, among the programs: the file handling, the File menu, the `Event::Chosen` arm, and the module comment. No change to `taaj::window`, `taaj::app`, `gui::chooser`, the display or the chooser.
- TheKernel's `kernel64/scripts/chooser-test.sh`: step 6 and its checks, the disk check for untitled.txt, and the header comment.
- Seen while reading, not changed: in `user/src/window.rs`, `choose`'s doc comment sits under `opacity`'s first lines ("How opaque the window's content is ..."), so `opacity` lost its doc and `choose` has both. It is a one-line move for whoever next touches the file.
- Docs: `docs/using-taaj.md`'s edit section, K279's row (era-19), its lane note, and MaK-WSL's desktop row in who-does-what.

## For the coordinator

- Merge after `chooser-1`, with TheKernel's `chooser-edit-1` (on chooser-1's kernel, 6dcd3d8; only chooser-test.sh).
- **With the edit-1..9 stack** (my earlier branches, not merged), the only file in common is `user/src/bin/edit.rs`, and it will conflict in three places. Keep both sides in each:
  - the module comment's key table (their Ctrl+R and `+LINE` lines; my Ctrl+O and Save as lines);
  - `MENUS` (their Search menu's Replace beside my File menu: different rows of the same table);
  - `main`'s argument parsing: edit-3's `edit +LINE FILE` and `FILE:LINE` forms, and my `[]` arm, no FILE. The merged match is `[]` (no file, as here), `[name]` and `[place, name]` (theirs, each through `open_given` here), then the usage line `edit [+LINE[:COLUMN]] [FILE]`.

## Testing note

- **Host:** nothing new to test on the host; the editing is `gui::text`'s, unchanged. `edit` builds on both architectures.
- **For the night: `make chooser64-test`.** Look for:
  - `[edit] a new text, no file: files through the chooser only`;
  - `[chooser] choice 7: /untitled.txt saved`;
  - `[edit] saved untitled.txt through the chooser: 13 bytes, 1 lines`;
  - `[edit] unsaved changes: ctrl+o again to drop them`;
  - `[edit] opened untitled.txt through the chooser: 1 lines, 13 bytes`.

  Then untitled.txt on the disk holds `hello chooser`.
- `make edit64-test` and `languages64-test` should pass unchanged (the save's log line is the same; their menu checks are on Search, or after the menu closes).
- By hand: `make run64`, `edit &`, type, Ctrl+S, Enter in the chooser; Ctrl+O, pick it again.
