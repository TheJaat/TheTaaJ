# search-1: files and settings found by name (K233's search launcher, its second part)

*Journal entry #NNN · MaK-WSL/desktop (Track F, 2026-12-10): K233's second part, the files and the settings. Stacked on `desktop-12`. Boot tests: for the night (the user's rule since 2026-12-04: develop in the day, test at night).*

## What was missing

desktop-12 made the panel menu's search, which finds programs. K233 also names files and settings. The menu can't search them:
- it is drawn by the display, and the display must never wait on the disk while it draws;
- reading the disk is the file service's work, and the display holds no channel to it.

So files are found by a program of its own, as GNOME's Files search and Windows' Explorer search are, not inside the shell's drawing.

## What changed

- **`gui::launcher`** (host-tested), three new pieces next to the menu's `Search`:
  - **`ranked(names, query)`:** the menu's ranking, for any list of names (a start, a word, inside, letters in order; ties in the list's order). `Search::results` now calls it, so the menu and search rank alike.
  - **`walk(root, reach, list)`:** every entry under `root`, breadth first, so that a walk cut short still has the nearest files.
    - It stops at `REACH` (4000 entries, 8 directories down) and says whether it reached everything.
    - It lists `/dev`, `/proc` and `/mnt` but doesn't go into them: devices, processes and other disks, each listing of which asks another service.
    - The listing is passed in as a function, so the walk is tested on the host with a made-up disk.
  - **`opener(path, is_dir)`:** the program that opens a found entry. A directory goes to `fileman`; `.png`, `.jpg` and `.jpeg` to `view`; `.wav` to `player`; `.html` and `.htm` to `browse`; anything else to `edit`. Case is ignored, and a name that is only an extension (`.png`) is not a picture.
- **`search [TEXT]`** (new, `user/src/bin/search.rs`, `APP_PROGRAMS`): a window with a typing field, the list of found entries, and a line with the count.
  - **At its start** it lists the disk once with `walk`. After that, each key narrows the list in memory and never asks the disk. Ctrl+R lists the disk again.
  - **Settings** come before files. They are the settings window's choices and the shell's `display` commands, as words: "pointer speed 2", "high contrast on", "magnifier 3", "keyboard dvorak", "screen reader on", "theme light", "monitors 2". Each says what it asks of the window server (`Request::Setting`).
  - **Keys:** Up, Down, Page Up and Page Down move the chosen row, while the field keeps the keys, so typing never stops narrowing.
  - **Enter, or a click on the chosen row:**
    - A setting is asked for, and search stays open.
    - A file is started in its opener through init (`taaj::start`), and search closes. If the opener doesn't start, the reason is shown and search stays open.
  - **Speech:** the screen reader says the count and the first found entry, or "nothing found for ...", and the setting asked for.
  - **Its log lines:** `[search] N files and directories listed`, `[search] "q": N found, first ...`, `[search] opened PATH with PROGRAM`, `[search] setting: ...`.
- **`user/manifests/search.manifest`:** windows, files, and init (to start the opener). The opener gets its own manifest's rights from init, not search's. search has no `tmp`, `dev` or `mnt`.

## Bugs

1. **F5 to list again was written for a key the toolkit doesn't have.** The first draft matched `Key::Csi(15)`.
   - **Cause:** `Csi` is the key decoder's state while it reads an escape sequence, not a `Key`. The decoder gives no function keys: anything other than the arrows, Home, End, Delete, Page Up and Page Down is dropped.
   - **Fix:** Ctrl+R (`Key::Control(b'r')`), which the decoder gives.
   - **Proof:** `make user64` builds `search`.

## Limits

- **The walk is bounded, not an index.** A disk with more than 4000 entries is searched in its nearest 4000, and the window says so. An index kept by the file service, updated on each change, would find everything at once. That is a file service change, for later.
- **Names only, not contents.** A search of what files contain is `grep`'s, in the shell.
- **Not in the menu.** The menu shows five programs (`LAUNCHERS`), and adding a sixth row is a window-manager change (its rows). `search` is started from the shell, or as `search TEXT`.
- **Settings are the window server's.** The settings window's own pages are another lane's (`settings.rs`). Their words are repeated here, not shared.
- **Text files open in `edit`,** including ones that aren't text. `edit` shows what it reads.

## Testing note

- **Host:**
  - `cd gui && cargo test launcher`: 10 passed, including 3 new tests:
    - a walk of a made-up disk: nearest first, `/dev` not gone into, and stopping by count and by depth both said;
    - files found by their own names: "pics" finds the directory, not what is in it, and ".txt" finds both, nearest first;
    - what opens what: a directory, PNG and JPEG (any case), WAV, HTML, a text, `/.png`, and `Makefile`.
  - `make user64`: `search` builds.
- **For the night:** no boot step. `search` is a big program (about 0.5 MB), so it is in `APP_PROGRAMS` (desktop-5's rule), on the full disk but on no test disk: the test disks' free space stays as it was. A boot step belongs on a test that puts it on its disk. If one does, its place is after every check that counts windows by number, since it opens a window: `search readme`, Enter, then `[search] opened ... with edit`, waited for with `next:` (focus-check-1's).
