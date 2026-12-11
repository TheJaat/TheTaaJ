# NNN - chooser-1: a file chooser for every application (K279)

Branch `chooser-1`, MaK-WSL/desktop (Track F), stacked on `desktop-19`
(Track B), which is stacked on `paint-1`. TheKernel branch `chooser-1`.

## What was missing

A program that saved or opened a file took a path - on its command line,
or typed into it - and had the whole file service to use it with: `paint`
needed `files`, so a bug in it, or a picture made to break its decoder,
could reach every file the user has. K279 (split from paint-1 by the
coordinator, 2026-12-11) asked for one chooser for every application,
running in its own process, so that an application gets only the file the
user picked.

Searched first: no chooser, portal or "open dialog" on any branch, in the
mailbox, `gui/`, `user/` or the app guide. The numbers taken here - window
requests 16 and 17, window event 21, display message 27 - are free on
every branch of TheTaaJ and TheKernel (checked 2026-12-11, all of
`origin/*`; window events 16 and 17 are SPEAK and LIGHT, a different
space from the requests).

## What changed

**The pieces.**

- `gui::chooser` (new, host-tested): what the chooser decides, with no
  system calls - plain names (`plain_name`: no `/`, not `.` or `..`, at
  most 64 bytes, never ending `.saving`), paths joined only from plain
  names (`join`, at most 16 deep and 255 bytes), the messages (`Forward`,
  `Chosen`, `DONE`, `ABANDONED`), and `Browser`: the folder's entries
  (folders first, sorted, at most 1000), the selection, the name typed,
  and the question before replacing a file. In an open, typing selects
  the first entry that begins with what is typed.
- The window protocol: `Request::Choose { save, title, name }` (16),
  `Request::Done(kept)` (17), `Event::Chosen { status, name }` (21, the
  file as its handle). `Request::decode` refuses a title over 48 bytes and
  a name that is not plain - a path never gets past the display.
- `abi::display::CHOSEN` (27, TheKernel): the chooser's answer, on a
  choice's own channel only. The display asserts it equals
  `gui::chooser::CHOSEN` at compile time.
- `idl/window.idl`, `idl/display.idl`, and the new `idl/chooser.idl`
  (protocol `chooser` 1: Forward 1, Done 2, Abandoned 3) describe them;
  `protocols/`'s tests check the generated encoders against gui's real
  ones, byte for byte (`chooser_messages_are_gui_s`, and the window
  request and event cases).
- `chooser` (new program, a service): started by init (`chooser.service`,
  `start chooser` in init.conf, built into the kernel's program list). It
  has the files (`files.out`) and its requests (`chooser.in`), nothing
  else.
- `taaj::app`: `App::choose_open`, `App::choose_save`, `App::saved`,
  `App::open_on`, `AppEvent::Chosen { status, name, file }` - the
  toolkit's version is 2.0 (below). `taaj::window::Window::choose`,
  `chosen`, `done`.
- `paint` with no FILE (or with only a size, `paint 800x600`) has no files
  of its own: Ctrl+O and Ctrl+S go through the chooser. `paint FILE.png`
  still saves to FILE as before (the coordinator: keep the command-line
  file).
- `choosecheck` (a test program, only on chooser64-test's disk).

**One request, from start to end.**

1. The program sends Choose on its own window's channel, so the display
   knows which window asks. The display refuses (Chosen `Refused`) a
   second request from a window that has one open, a fifth at once from
   all windows (CHOICES_MAX 4), and one from the chooser's own window.
2. The display makes a channel for this one choice and sends Forward -
   the window's number, save or open, the title, the suggested name - to
   the chooser on `chooser.in`, with the chooser's end of it. `chooser.in`
   is a pair init makes (`keeper.pair("chooser.out")`), granted to the
   display and the chooser only. It is not a name in the registry: any
   program can look a name up, and could then pose as the display to the
   chooser.
3. The chooser opens its window **on the choice's channel**
   (`App::open_on`), not on "windows". The display knows from that which
   window is the chooser's, and marks it (`Client::chooser`).
4. The user picks. Only the user can: keys and the pointer come to the
   display from the drivers alone (the shell keeps "keys" and "display"
   from the programs it starts), and the display lets nothing else into
   the chooser's window - an input method's text (Commit) is not let in,
   nothing is dropped on it (drag and drop), and it is not kept in the
   display's hold (below). No message from the application reaches the
   chooser: the application's only part is the request.
5. The chooser opens the file with only the rights asked for: an open,
   `open::READ`; a save, `NAME.saving` with `WRITE | CREATE | TRUNCATE`.
   A directory is refused. It sends CHOSEN (27) with a copy of the file's
   channel; the display passes it to the window that asked as Chosen,
   with the handle. The application gets that one file, and the name -
   never a path, never a directory.
6. A save: the application writes the file and sends Done(true). The
   display passes DONE to the chooser, which renames `NAME.saving` over
   `NAME` - one commit on TaajFS, as paint-1 found. Done(false), the
   window closing first (ABANDONED), or the choice's channel closing (the
   display gone) - and the chooser removes `NAME.saving`: NAME is as it
   was.

**Where it starts.** The request carries no folder. The chooser starts in
the folder it last picked from (the top at first): there are no users'
homes until K108, which should make it the user's own.

**Replacing a file** is asked in the chooser's window ("Replace /NAME?";
Enter or `y` yes, Escape or `n` back) before the file is opened.

## Bugs

1. **The toolkit's lock caught a breaking change** (found by `gui`'s
   `the_toolkit_is_as_its_lock_says`). *Evidence:* "the toolkit's
   interface is not its lock's: added - the minor version must go up",
   listing `AppEvent.Chosen` and the four methods. *Cause:* a variant
   added to `AppEvent` is, by the app guide's own table, a change - a
   `match` on it with no `_` arm no longer covers it; `calc`, `calendar`,
   `clock`, `player` and `search` all needed an arm to build. The test
   counts it only as "added". *Fix:* toolkit 2.0, not 1.2: the lock
   written again, the app guide's history row says what a 1.x program
   needs (one `AppEvent::Chosen { .. }` arm). desktop-9's own later
   commit (not merged here) makes its additions 1.2; whoever merges the
   two writes the lock once more, still 2.0. *Proof:* the test passes on
   the new lock; every program builds.
2. **The display's hold would have brought the chooser's window back
   unprotected** (found reading `keep_window`). *Cause:* the display keeps
   every window in its hold (K204) and, after a crash, takes them back as
   ordinary windows - `chooser` would have been false, and a choice's
   channel does not survive the display. *Fix:* the chooser's window is
   never kept (`keep_window` skips it, and the copy kept at OPEN is
   forgotten when the window is found to be the chooser's). After a
   display crash the chooser sees its window gone, answers nothing, and a
   save waiting for Done sees its channel closed and removes
   `NAME.saving`.
3. **A boot check that would have passed its waits at once.** *Evidence:*
   `qemu-boot.sh`'s `see:TEXT` looks for TEXT anywhere in the whole log,
   so the second "the chooser's window is open" wait passes on the first
   one's line, and keys go to a window that is not there yet. *Fix:* every
   wait in `chooser-test.sh` is on a line written once: the chooser
   numbers its choices (`[chooser] choice 3 for window 9: ...`), the three
   paints are told apart by their sizes (`paint`, `paint 641x400`, `paint
   642x400` - a new form of the command, a canvas with no file), and they
   close with 1, 2 and 0 strokes left to undo. *Proof:* written, not
   booted (development only, by the coordinator's rule); the night run
   proves it.
4. **The desktop-19 merge** left `ime`'s match without `Event::SpeakAfter`
   (E0004): Track B added SpeakAfter (19) on desktop-19 and paint-1 had
   Redraw (20) beside it. *Fix:* both kept, everywhere they are matched
   and in the protocol's round-trip tests (the merge commit).
5. **video: a paused film's window stayed blank after the display
   restarted** - desktop-19's Redraw is told as `AppEvent::Theme`, and
   `video` drew only when a frame came. Fixed in its own commit before the
   chooser's (`video: the last frame drawn again ...`), written up in
   video-1's journal, bug 2.

6. **`opacity`'s doc comment swallowed by the chooser's** (Track B
   found it). *Cause:* `Window::choose`, `chosen` and `done` were put in
   `user/src/window.rs` between `opacity`'s comment and `opacity`, so the
   first five lines of its comment sat above `choose`'s and `opacity` was
   left with none. *Fix:* the comment back above `opacity` (its own
   commit). *Proof:* read; it builds.
7. **A save replaced a symbolic link with a plain file, and dropped the
   file's mode and attributes** (the coordinator, 2026-12-11). *Cause:*
   paint's save (and the chooser's, and edit's by the same pattern) wrote
   `NAME.saving` beside the *name* and renamed it over the name: if NAME
   was a link, the link's own name became a plain file and the link's
   target was left unchanged; and the new file was made with the default
   mode and no attributes, which the rename then put in place of the old
   file's. *Fix:* `fileserver::save` (new), used by paint and the
   chooser: `place` follows the name through every link (the last one
   too; a link to nothing yet is followed, and the save makes its
   target) and puts `TARGET.saving` beside the target; `put_in_place`
   copies the old file's mode and attributes onto `TARGET.saving`, then
   renames it over TARGET; any failed step removes `TARGET.saving`. A
   store that keeps no modes or attributes (FAT: NotSupported) has
   nothing to lose. `taaj::files::Files` implements its `Beside` trait.
   *Proof:* three host tests on a real TaajFS volume in memory
   (`fileserver::save::tests`: a save through a link, a link to a link,
   a linked directory and a dangling link; the mode 0o600 and an
   attribute kept, a new file given only the defaults; a given-up save
   and a failed rename leave the file and no `.saving`), and a boot step
   in `paint-test.sh` (written, not booted): `ln -s art/old.png lnk.png`,
   `paint lnk.png`, Ctrl+S - lnk.png must still be the link, art/old.png
   the saved PNG with its `tag` attribute, no `.saving` left.
   **For `chooser-edit-1` (Track B, stacked on this branch):** edit's
   `edit FILE` save follows the same write-beside-then-rename pattern,
   so it has the same two faults. Once this commit is merged in, edit's
   save should go through `fileserver::save::place` / `put_in_place` /
   `give_up` with `&Files` (as `paint`'s `save` does), and the chooser's
   own save path needs nothing more.

## Limits

- One chooser window at a time: the chooser serves the display's requests
  in turn, so a second application's request waits until the first is
  picked or cancelled. Saves waiting for Done do not block it (at most 4;
  a fifth is answered Failed).
- If the application closes while the chooser's window is still open, the
  window stays until the user answers it; the answer then goes nowhere (a
  save's `NAME.saving` is made, then removed).
- The display's crash ends every choice open (bug 2); the user asks again.
- No users' homes (K108): the starting folder is the last used one, from
  the top. Names are shown in the toolkit's ASCII font; other characters
  as `?` (they are still picked and saved correctly).
- `edit`, `view`, `video` and `player` still take a path; moving them onto
  the chooser is K279's rest.
- A save always writes a new file: an application cannot append to, or
  read, the file it saves over.
- A save keeps the old file's mode and attributes, not its owner and
  group (TheTaaJ has no users yet, K108) and not its other hard links: a
  file with a second name (J109) is replaced under the name saved to
  only, as with every editor that saves by renaming.

## Testing note

- Host: `fileserver` save 3 (links, mode and attributes, failures);
  `gui` 212 (`gui::chooser` 8: plain names, joins, messages both
  ways, the browser's keys, the replace question, the type-ahead, the
  save's ending; the window protocol's Choose, Done and Chosen and their
  refusals), `protocols` 43 (the generated encoders against gui's),
  `abi` 63, `servicefile` 11; `make idl idl-check`, `make user64
  unsafe-check` (the kernel linted with the chooser built in), lanes-check.
- Boot (written, not booted - by the night run): `chooser64-test` in
  test64 (`kernel/kernel64/scripts/chooser-test.sh`). paint saves a new
  picture through the chooser; a second save is asked before replacing,
  `n` and Escape cancel it, `y` replaces it; Ctrl+O opens it again by
  typing its name; `choosecheck twice` is refused a second request and
  never sends a path; `choosecheck abandon` is given a file, writes to it
  and ends - the chooser removes `picture.png.saving`. The disk is then
  read on the host: picture.png is the 641x400 PNG saved in step 2, and no
  `.saving` is left.
