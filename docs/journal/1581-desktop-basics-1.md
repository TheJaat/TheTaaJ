# desktop-basics-1: switching off from the menu, the desk's own menu, a picture as the wallpaper, samples to open

*Journal entry · TheJat-WSL/desktop, 2026-12-28. On `stack-night-4` (657ac4f15; TheKernel 859886a0). The menu's power group and its question (`gui::apps::Power`, `gui::deskmenu::Confirm`), the desk's menu (`gui::deskmenu::DeskMenu`), the kept wallpaper (`gui::wallpaper`'s `Fit`, `Choice`, `place`, `to_send`; `gui::protocol::DeskPicture`; the new program `wallpaper`), an entry that opens a path (`open`, `gui/apps/optional/samples.entry`), the display (`user/src/bin/display.rs`), the shell (`!` words and paths from the terminal, `wallpaper --boot`), power's `CanSuspend` (`idl/power.idl`, `idl/abi.lock`, `devices::power::passed_from_watch`), Settings' Wallpaper page, Files opening a file, `gui::launcher::opener` (.avi), `tools/make-samples.py` and `tools/put-samples.sh` (the run disk's /Samples), NetSurf's default search (ports/netsurf/netsurf-taaj.patch); TheKernel's `abi::stream` (`LAUNCH_DESKTOP`, `desktop_asked`, `launched_path`), `abi::power::CAN_SUSPEND` and `kernel64/scripts/gui-test.sh` (the menu's rows); docs/using-taaj.md, docs/app-guide.md.*

## Why

The user tried the run disk in VMware and asked six things. Five are this step:

1. Where are switching off, restarting and logging off? Only `poweroff` and `reboot` typed in a terminal did it.
2. How are the players and the viewer tried, with no files on the disk?
3. Is there no menu on the desk's right button?
4. Can a picture be the wallpaper? Only `view`'s `w` set one, for the session.
5. NetSurf's search went to Google, which answers a browser without JavaScript with "turn on JavaScript to keep searching".

## Design

### The power group (gui/src/apps.rs, gui/src/deskmenu.rs, display.rs)

- **Ordinary menu rows.** Lock, Sleep, Restart and Shut down are entries (`Entry.power`) put at the foot of the rows the menu shows (`with_power`, from `Desktop::menu_room`). The window manager's rows, the search (`shut`, `off`, `restart`), the digits and the screen reader need nothing new. An entry file cannot name one: `parse` never sets `power`, and the group is made again each time the menu is built.
- **No power in the display.** Lock is the display's own lock (as Ctrl+Alt+L). Sleep, Restart and Shut down are asked of the terminal's shell: `Event::Launch("!suspend")` (`"!reboot"`, `"!poweroff"`), which the terminal sends on as its LAUNCH. The shell reads `!` and one of `abi::stream::DESKTOP_COMMANDS` (`desktop_asked`) and runs that line as if it were typed: the same path, rights and service stopping as the commands. Any other word after `!` is not one: it falls to the usual program lookup, which finds no program named `!x`.
- **The question.** Restart and Shut down ask first (`Confirm`): the action, how many windows are open and that what they have not saved is lost, the action's button focused. Enter or the button goes ahead; Escape, Cancel or a press outside keeps working. Tab and the arrows move. Every key goes to it while it is up, its release too, so the Enter that answered never reaches a window. A window covering the screen is left first. The screen reader says the question and each button.
- **Sleep only where it can.** A new power.watch request, `CanSuspend 18`, answered by power from the firmware's `can_suspend` (`SuspendAbility`). Init passes it like THERMAL (`passed_from_watch`). The display asks on its names, as it looks up settingsd: init gives a service its names among its file's grants, not as SERVICES. Asked again every 30 s, ten times at most, while power is not yet there to answer.
- **No logging off.** The run disk has one user. A machine with log-ins has its own session ending (K279), which this step does not touch.

### The desk's menu (gui/src/deskmenu.rs, display.rs, look.rs)

- **Where.** A right press on the bare desk: not a window, an icon or the panel's menus. Or the Menu key, or Shift+F10, when no window has the keys or the desk's icons do (Super+D). By a key it opens at the chosen icon or the desk's top-left corner, its first row chosen. It flips left or up near an edge, and stays on the desk.
- **Rows.** Change wallpaper... (Settings), Settings, Open terminal (each a LAUNCH, as the menu sends) and Arrange icons by name / as installed. The order is kept in `desktop.icon-order` and read back at the next start.
- **Closing.** Escape, a press outside it (which goes no further), or a row chosen. While it is open the pointer and the keys are its own.
- **Drawn** with the panel menu's row (`look::draw_menu_row`). It and the question are among the rectangles that windows' content is never put over (`popup_rects`, used by both of those paths).

### The kept wallpaper (gui/src/wallpaper.rs, protocol.rs, user/src/bin/wallpaper.rs, display.rs, settings.rs)

- **Two settings.** `desktop.wallpaper` is `drawn` (or nothing kept: the default) or an absolute path - since the second review only one in a public place or the store (Bugs, 7). `desktop.wallpaper-fit` is `fill` (the default, as other desktops: no bars), `fit` or `centre`. Both are read as untrusted text (`Choice::read`, `Fit::read`).
- **Decoded outside the display.** The display has no file service, and a picture is a parser's input. `wallpaper` reads the file (16 MiB at most), decodes it (8192 a side, 16 Mpx since the second review; 30 s at most), crops or scales it to at most 2048 a side (`to_send`), and gives the display XRGB8888 pixels in a sealed memory object with `DeskPicture` (10 bytes: sides and fit). No window is opened. The display takes the message on any door a window may be opened through, checks that the memory holds the pixels and is sealed, and draws with `place`. Any window can already send `Request::Wallpaper`, so this is no new right. Anything wrong (gone, not a picture, too big) and `wallpaper` gives the drawn one again, and says why in its log.
- **Who runs it.** The first shell at boot (`wallpaper --boot`: nothing for the drawn one). And the shell again when the display sees either setting change: `!wallpaper`, half a second after the last change, so that a picture and its fit set together are one run. So setting it is enough: the Settings page, `setting set`, or `wallpaper PATH [fit]`, which decodes the file first so a file that is not a picture is never kept.
- **Kept across a display restart.** The hold now keeps 10 bytes (sides, fit, XRGB). A display before this kept 8, still read as a filled window picture.
- **Settings.** A row Desktop / Wallpaper opens a page: Drawn or the three sample pictures (`gui::wallpaper::SAMPLES`), and Fill, Fit, Centre. Each is written to settingsd as the Voice page writes. The window grew 45 pixels (688, within 1024x768 under the panel). The shorter heights tighten, host-tested at 688, 536 and 416.

### Samples (tools/make-samples.py, tools/put-samples.sh, apps.rs, shell.rs, fileman.rs)

- **Made, not downloaded.** Standard-library Python: two 1920x1080 PNGs (green hills and a sun; dusk over the sea), TheTaaJ's mark (512x512 PNG), a 640x360 JPEG mosaic (make-test-avi's DC-only encoder), two WAV tunes (16-bit mono 22050 Hz: 20 s and 8 s), and a 6 s 320x240 Motion JPEG AVI with sound. 1,722,402 bytes in all. The script fails if the total passes 5 MB. Every pixel, sample and frame is the same on every host: no time, and a fixed seed. The PNGs' compressed bytes are the host zlib's, so another zlib may give other bytes for the same pictures; the WAVs, the AVI and the JPEG are written byte by byte.
- **On the run disk** in `/Samples/{Pictures,Music,Videos}` (`make samples`, a run-disk prerequisite).
- **Opened from the desk.** An entry may `open` a path instead of starting a program: absolute, at most 56 characters (`abi::stream::LAUNCH_PATH_MAX`, what the terminal's 64-byte LAUNCH carries), with no blank, quote, backslash or dot part. `name` must be given, and both `program` and `open` is refused. The display sends the path as a LAUNCH, and the shell opens it as a Ctrl+clicked path (`open_clicked`): a folder in Files. The optional Samples entry shows where the first shell finds `/Samples` (`desktop.installed`, which now carries that path too). It is also a desk icon.
- **Files opens files.** Enter, a click on the chosen row, or the right button's Open on a file starts its kind's program through init (`uses init`), as `search` does, with that program's own rights: a picture in `view`, a WAV in `player`, an AVI in `video` (new in `opener`), a page in `browse`, anything else in `edit`. Before this, Files only went into folders.

### NetSurf (ports/netsurf/netsurf-taaj.patch)

- **The default provider** is DuckDuckGo Lite (`desktop/searchweb.c`'s built-in list): `https://lite.duckduckgo.com/lite/?q=`, a page with no JavaScript.
- **The URL bar** (`fb_url_enter`): text that is not an address (a blank in it, or no `.`, `:` or `/`, and not `localhost`) is searched there. It is percent-encoded, with blanks as `+`.
- **The welcome page** has a DuckDuckGo Lite form and link instead of Google's.

## Bugs

### 1. The display has never watched power when init starts it (found, not fixed here)

- **Evidence.** In gui64-test's log, power says `a watcher added (1 now)` once: the file service's hold. The display's `watch_power` never got a watch. My first CanSuspend ask, sent next to it, was never answered, and Sleep never showed.
- **Cause.** `taaj::power_watch` looks power.watch up on `taaj::services()`, the SERVICES startup flag. Init gives the display its names as startup handle 10 (`grant names send`), not as that flag. So the panel's battery and source, and the lock drawn before a suspend (k125-lock-1), never happen in a display init starts.
- **Here.** CanSuspend is asked on the names handle, as settingsd is (`ask_can_suspend`). gui64-test then said `menu: Sleep shown - this machine can suspend`.
- **Not fixed.** Giving the display its watch would make it a suspend holder and lock the screen at each suspend. suspend-test types into the shell after the wake, which would then type into the lock. That needs its own step, with suspend-test changed with it. Told in the hand-over.

### 2. gui64-test's menu line

- **Evidence.** The first gui64-test: `FAIL: Down did not choose the next program in the menu`.
- **Cause.** The search line lists every row, and the power group is now among them.
- **Fix.** The check now expects `, Lock(, Sleep)?, Restart, Shut down` after the entries (`gui-test.sh`). The "menu: N entries" count leaves the group out, as before.

### 3. The window wallpaper's log line

- **Evidence.** The second gui64-test: `FAIL: view's w did not give the display a wallpaper`.
- **Cause.** The display's line had become `wallpaper 64x32, fill, from window 10`.
- **Fix.** The fit is said only for `wallpaper`'s picture: `wallpaper WxH (fit), from wallpaper`. A window's line is as it was.

### 4. The desk menu's right-edge clamp was untested

A hand mutant that removed it survived. A press past the desk (a second monitor, a desk that shrank) is now tested to leave the menu wholly on the desk.

### 5. Found by the independent review, before any commit

- **A path of 33 to 56 characters was dropped without a word.** `Event::Launch` took at most 32 bytes (the title's limit), and `ask_shell` said "asked" anyway. It now takes `protocol::LAUNCH_MAX` (56: the terminal's 64-byte LAUNCH less its 8-byte mark), tested and held equal to `apps::OPEN_MAX` and `abi::stream::LAUNCH_PATH_MAX`. A longer one is refused and said.
- **The power group's commands came back as a line.** At the prompt it would be joined to what was half typed (`ls` and `reboot` make `lsreboot`). Behind a running program it would wait, and switch the machine off minutes after the question. The shell now calls its builtins (`power`, `ask_power`) at once, as `open_clicked` is called for a path.
- **A setting changed again and again started `wallpaper` again and again.** Each run decodes up to 32 Mpx, and the half-second wait only moved with each change. Now at most one run every 3 s (`WALLPAPER_EVERY`).
- **The question or the desk's menu could be left taking the keys out of sight**, under a window covering the screen (Super+F) or after the lock. A Shut down still focused after the passphrase would take the next Enter. Both are now closed when a window covers the screen and when the system's screen or the lock comes up (`drop_overlays`).
- **Smaller.** "Cannot suspend" was asked again at each of the next menu openings; once answered it is never asked again. `DeskPicture`'s doc said "the screen's format"; it is XRGB8888, converted by the display. `make samples` runs Python with `-B`, so no `__pycache__` is left in tools/.
- **Noted, not changed.** Files' `uses init` lets it start any program with that program's own rights, as `search` does. `taaj::start` looks in `/` before `/bin`, as for search, and does not look in `/system/bin`: a package's player is opened by the shell's Ctrl+click but not by Files. What may write `desktop.wallpaper` was a confused deputy at first: Bugs, 7.

### 6. Found by the run-disk boot at 1920x1080

- **`wallpaper /Samples/Pictures/hills.png` refused its own path.** The program said `not a path a wallpaper can be kept as`. `Files::resolve` gives a path without its leading `/` ("Samples/Pictures/hills.png"), which the setting refuses. It is now made whole with `path::display`, as Files does for its start.
- **Cut words in the pixel font.** The desk's menu showed "Change wallpape..." and "Arrange icons b...". The question showed "work not save..." and a "Shut ..." button. The host tests had measured labels at 8 pixels a character; the pixel font is 12. The menu is now 344 wide and the buttons 128. The question's detail goes on two lines, split after its colon (`Confirm::detail_lines`). The tests now measure every label, line and button with `look::Chrome` in both faces, for 0 to 999 windows.
- **The log said "1 windows open".** Now "1 window open".

### 7. Found by the second review (round 2)

- **The wallpaper's path was a confused deputy (medium).** Anyone given `settings.change` - a package's program among them - could set `desktop.wallpaper` to any absolute path. At every boot the first shell, which may read the whole disk, started `wallpaper`, which read that file with the shell's rights and put it on the screen. So a program allowed to change settings but not to read `/home/ann/secret.png` could have it shown (and screenshotted, or read back by anything that may look at the screen).
  - **The threat model now.** The setting is untrusted text from anyone with `settings.change`. The boot's run and the display's re-runs read only what everyone may see anyway: the public pictures (`/Samples/Pictures/`, `/system/share/wallpapers/`) and the wallpaper's store (`/var/wallpaper/current.png` or `.jpg`, nothing else in it) - `gui::wallpaper::may_show`/`read_shown`. Any other value is refused, logged, and the drawn wallpaper shown. Each part of the path is `lstat`ed: a plain directory, then a plain file. So a symbolic link put in a public place or the store by someone who may write there does not lead the boot's run to a file they cannot read.
  - **A picture of one's own** is copied into the store when that person types `wallpaper PATH` in their shell (round 2b: by the shell, not by `wallpaper`). It is read with their rights only, so only what they may read. The setting then names the store. Settings offers only the samples, which are public.
  - **Rights.** When the shell starts it to show the kept picture (at boot, and on the display's LAUNCH_DESKTOP "wallpaper"), it uses a new grant, `Grant::UsualLooking`: the manifest's names (signed programs only, as `Usual`), each its read-only one. Round 2 gave the program `uses files` for the copy; round 2b moved the copy to the shell (below).
  - **Left.** A person who may write the store or a public place may show their own picture to whoever is at the screen. That is no more than any window's `Request::Wallpaper`. Between the `lstat`s and the read a writer of those places could swap in a link: a race window of one file read, at boot. Hard links made by such a writer to a file they cannot read are the file system's question (TaajFS's link rules), not this program's.
- **Round 2b: the decoder held the files to change (medium, the re-review).** Round 2 gave `wallpaper` `uses files` for the store copy, so `wallpaper PATH` decoded untrusted bytes in a process that could change all the person's files. Now decoding and writing are apart:
  - `wallpaper` has the files to read only again (`uses files from files.look`). It keeps only a public picture or the store's, and refuses any other path.
  - The shell does the copy, since it holds the person's files to change anyway (`Shell::wallpaper_into_store`). On `wallpaper PATH [FIT]` with PATH outside the public places, it looks only at the first bytes for the kind (`gui::wallpaper::store_file`: PNG's signature or JPEG's FF D8 FF), with no decoding. It copies the bytes (16 MB at most) into a new file in /var/wallpaper.
  - That copy is decoded by `wallpaper --check`, started read-only, and only a copy that decodes is renamed over `current.png` or `current.jpg`. Then `wallpaper` is run with the store's name and keeps it. A file that will not decode leaves the store as it was.
  - No new service or scoped grant was needed: the shell's rights are the person's, so this gives nothing new. The writer can write only what the shell's own code writes: one new file in /var/wallpaper and one rename.
- **Round 2b: the showing run held settings.change (medium).** `Grant::UsualLooking` now maps through `servicefile::looking_only`, an allow-list (`LOOKING`). files, tmp and mnt become their `.look` names, and settings.change becomes settings (read and watch). windows, packages and swap pass. Any other name (disk, init, settings.admin, a future one) is not given. A host test in servicefile checks the mapping, including the wallpaper manifest.
- **Round 2b: the store in a person's view (low).** The shell's files are its root with a private channel opened early (`open_private_root`: the same root, a twin channel), so /var/wallpaper is the same directory for the first shell and the boot's run. In a K108 user's session the view shows the system read-only (`open::VIEW`). There `wallpaper PATH` cannot make the store's file and says so; the user may still choose a public picture. The wallpaper is the machine's, kept in the machine's settings, so one store is intended.
- **Round 2b: the store's symlink race (low).** Round 2 removed `current.png.saving` and then wrote it. Something could be put there in between. The copy now goes into a new name of its own (`new-PID-TICKS.saving`), opened `WRITE | CREATE | EXCLUSIVE | NOFOLLOW`. A file or link already there is refused, never written through. After the copy, `lstat` checks the result is a plain file of the bytes written. The rename replaces whatever `current.*` is, a link included, without following it.
  - **Left.** /var and /var/wallpaper are `lstat`ed as plain directories before the open. A writer of /var could swap one for a link between that check and the open: the new file would then land in a directory of their choosing that the person may write. The bytes would be only the person's own picture.
- **Round 2c (the third review's small points).**
  - **The old picture went before the setting moved.** The store's picture of the other kind was removed as soon as the copy was renamed, while the setting still named it. Now it is removed only after `wallpaper` has kept the new one and exited 0 (`Shell::forget_other_wallpaper`). A copy kept in the background (`&`) leaves the other file in place.
  - **`--check` had more names than it needs.** It now gets only the files, /tmp and /mnt to read (`servicefile::checking_only`, table `CHECKING`, through a new `Grant::Checking`). It gets no windows, settings, packages or swap, so a decoder bug there can open no window. The showing run keeps windows and packages.
  - **Rename by path after a check by path.** `--check` now also checks each part of the path (`no_links`), and the shell `lstat`s the copy again, its kind and size, just before the rename. /var and /var/wallpaper must be writable by their owner only (said in `gui::wallpaper::STORE` and using-taaj.md).
  - **Stale copies.** Before each copy the shell sweeps the store of earlier shells' copies: files or links named exactly `new-DIGITS-DIGITS.saving` (`gui::wallpaper::is_store_copy`), removed without following them, and never a directory.
  - **Long source paths.** The source path went through the setting's checks, so a path over the setting's limit was refused. Only the store's name goes in the setting now; the source may be as long as the file system allows.
  - using-taaj.md says `wallpaper PATH` waits for the check (up to 30 s).
- **Memory (low-medium).** Each setting change started another `wallpaper`, and several could decode 32 Mpx pictures at once. Now the shell keeps the one it started last. Starting the next kills it if it still runs, and waits up to a second for it to end. The newest wins. The limits are lower (16 Mpx, with `DECODED_MAX` 64 MiB checked against them when compiled). A thread ends the process after 30 s (`TIME_MAX`).
- **Packages could pose as the power group (low).** A package's entry named "Lock" sat above the real one and started its own program. `menu_with` now refuses any entry named Lock, Sleep, Restart or Shut down (any case, trimmed). An entry using one of their icons (lock, sleep, restart, power) loses the icon and is kept.
- **Sealing was promised, not checked (low).** The display now calls MEMORY_SEAL on a wallpaper's memory before mapping it, both `Request::Wallpaper`'s and DESK_PICTURE's, and on the one restored from the hold. MEMORY_SEAL answers Ok for an object that is already sealed, through any handle. One that is not sealed is sealed only if the handle has WRITE and nobody maps it writable. Otherwise the wallpaper is refused (`its wallpaper's memory is not sealed, refused`). Both senders (`Window::wallpaper`, `wallpaper`) already sealed.
- **The IDL.** `idl/window.idl`'s Launch said 1 to TITLE_MAX bytes: it is LAUNCH_MAX (56) since round 1. DESK_PICTURE (kind 7) was missing: it is a reply on "windows" now, and `idl/abi.lock` gained its line under window 1. A new message is no changed layout, so the version stays. `make idl-check` passes.
- **Docs.** apps.rs named `abi::stream::LAUNCH_POWER`, which does not exist: it is LAUNCH_DESKTOP. make-samples.py claimed the same bytes on every host: the PNGs depend on zlib, so it now says the pixels are the same.

## Tests

- **gui** (`cargo test --release`): 471 lib tests and the toolkit API lock. New tests:
  - the power group's place, names, search words and Sleep;
  - an entry that opens a path, and its refusals;
  - `samples.entry` in the optional list;
  - the desk menu's placement, presses and keys;
  - the question's keys, presses, layout and words;
  - `Fit`/`Choice` parsing, `place` for fill/fit/centre and a bounds sweep, `to_send`;
  - `DeskPicture` encode and decode;
  - `wallpaper::shown`;
  - `.avi` to video;
  - drawing the desk menu and the question;
  - the Settings column at 688/536/416.
- **TheKernel's abi**: 155, with `desktop_asked` and `launched_path`. **devices**: 355. **servicefile**: 73 + 9 (the wallpaper manifest, fileman's `uses init`).
- **Hand mutants**: 12 on the new logic (the group's place, its removal, `open`'s `..`, `program`+`open`, the fit code, both menu clamps, the drawn name, the .avi opener, the menu's lit row, the question's focus, `desktop_asked`'s exact match). 11 were killed at once; the twelfth after the test above.
- **Boots** (KVM). gui64-test, screen64-test, quickboot64-test and boot64-test all passed on the version before the review. gui64-test, screen64-test and quickboot64-test passed again after the review's and the run disk's fixes.
- **NetSurf**: `make netsurf64` built with the patch (3,861,592 bytes). The binary carries the DuckDuckGo Lite address, and the welcome page has its form.
- **The run disk at 1920x1080** (KVM, intel-hda), keyed by a script. Each step was seen in the log and screendumped:
  - the desk with the Samples icon;
  - the menu's foot (Lock, Sleep, Restart, Shut down);
  - Shut down's question, cancelled with Escape;
  - the desk's menu from a right press;
  - `wallpaper /Samples/Pictures/hills.png` (`1920x1080, sent 1920x1080, fill`), the desk showing it;
  - view on taaj.png;
  - player on steps.wav (`7720 ms at 22050 Hz`, playing);
  - video on bounce.avi (`played to the end: 71 frames shown, 0 passed over`);
  - Samples from the menu, Files in /Samples (`4 entries`);
  - Files going into Pictures and opening hills.png (`opened /Samples/Pictures/hills.png with view`);
  - NetSurf's welcome page with "Search with DuckDuckGo Lite".
  
  Not tried: a search sent to DuckDuckGo over the network.
- **Round 2 (the second review's fixes).**
  - **gui**: 474 lib tests. New: `only_public_pictures_and_the_store_are_shown` (`may_show`/`read_shown`: the samples, a package's, both store files; refused: a home file, /etc, other names in or beside the store, a root alone, look-alike roots, case, `..` out of a root); `shown` for refused and store values; `no_entry_file_may_pose_as_the_power_group` (every power name in any case refused; power icons let go; the group's names and icons once each after `with_power`).
  - **servicefile**: 73 + 9 (the manifests, with `wallcheck` and the wallpaper's `uses files`). `make idl-check` passes.
  - **Hand mutants**: 12 on the new logic (`may_show` always true, without its length check, the whole store directory, roots without their `/`; `read_shown` without `may_show`, Drawn refused; `shown` not using `read_shown`, without "your picture"; the power-name match exact-case or never; the icon check never, the icon kept). All 12 killed.
  - **Boots** (KVM): gui64-test, screen64-test and quickboot64-test passed. gui64-test now also runs `wallcheck`: `[display] wallpaper: its wallpaper's memory is not sealed, refused`, then `wallpaper 2x2 (fill), from wallpaper` and `wallpaper: none, from wallpaper`. Its log shows the boot's run given `files=files.look`.
  - **The run disk at 1920x1080**, two boots of one disk:
    - Settings, Desktop, Wallpaper, Hills (`asked: wallpaper Hills`), then `[wallpaper] /Samples/Pictures/hills.png: 1920x1080, sent 1920x1080, fill`, then poweroff.
    - The second boot showed Hills from `--boot`.
    - `setting set desktop.wallpaper /etc/passwd` was refused (`is not a picture a wallpaper is shown from`), and the drawn wallpaper shown.
    - `cp` of dusk.png to `/dusk.png`, then `wallpaper /dusk.png`: `copied to /var/wallpaper/current.png, the store`, then shown from the store. That run was given `files` (a person's run); every showing run was given `files=files.look`.
    - `setting set desktop.wallpaper /dusk.png` was refused.
- **Round 2b.**
  - **gui**: 475 lib tests (new: `the_store_file_is_chosen_by_the_first_bytes_only`). **servicefile**: 74 + 9 (new: `looking_only_gives_read_only_names_and_nothing_else`; the user manifests' list test with the read-only wallpaper manifest).
  - **Hand mutants**: 9 (each LOOKING mapping made writable: files, tmp, mnt, settings.change; an unknown name passed through; the program's name replaced; PNG's signature shortened, JPEG's too; the kinds' files swapped). All 9 killed.
  - **Boots**: gui64-test, screen64-test and quickboot64-test passed. The showing run is given `settings` now, not `settings=settings.change`.
  - **The run disk**, the same two boots, now with one more step:
    - Hills was kept from Settings and shown after the reboot. `/etc/passwd` was refused.
    - `wallpaper /dusk.png`: `wallpaper --check` decoded `/var/wallpaper/new-27-3928.saving`, the shell renamed it to current.png (`[shell] wallpaper: /dusk.png copied to /var/wallpaper/current.png, the store`), and it was kept and shown.
    - `echo hello > /bad.png`, `wallpaper /bad.png`: `not a PNG or JPEG picture - not kept`.
    - `setting set desktop.wallpaper /dusk.png` was refused.
    - No `wallpaper` run was given `files` to change: every run had `files=files.look`, and only the keeping run had `settings=settings.change`.
- **Round 2c.**
  - **gui**: 476 lib tests, with the new `only_the_shells_copies_are_swept`. **servicefile**: 75 + 9, with the new `checking_only_gives_the_files_to_read_and_nothing_else` and tmp.look/mnt.look rows in the looking test.
  - **Hand mutants**: 4 (CHECKING's files made writable, checking given LOOKING, the sweep pattern taking any middle, empty numbers taken). All 4 killed.
  - **Boots**: gui64-test and quickboot64-test passed.
  - **The run disk**, two boots:
    - Hills was kept from Settings and shown after the reboot; `/etc/passwd` was refused.
    - `wallpaper /m.jpg` (the JPEG mosaic) went to current.jpg. `--check` was given only `files=files.look tmp=tmp.look mnt=mnt.look`.
    - A 205-byte source path (three 60-letter directories) was copied to current.png, kept and shown.
    - After that keep, current.jpg was gone: a setting naming it showed `no such file or directory - the drawn wallpaper instead`.
    - `/bad.png` (text) was refused before any copy, and a setting naming it was refused.

## Testing note

```
cd gui && cargo test --release
cd kernel/abi && cargo test --release
cd devices && cargo test --release
cd servicefile && cargo test --release
make idl-check
make gui64-test screen64-test quickboot64-test boot64-test   # gui64 runs wallcheck: an unsealed wallpaper refused
make netsurf64            # the patch applies and builds
make run-iso64 run-disk   # /Samples, wallpaper, NetSurf with DuckDuckGo Lite
```

By hand on the run disk:

- The menu's foot has Lock, Sleep (QEMU and most PCs), Restart and Shut down. Shut down asks, and Escape keeps working.
- A right click on the desk opens its menu.
- Settings, Desktop, Wallpaper, Hills: the desk shows the picture at once, and again after a reboot.
- `setting set desktop.wallpaper /etc/passwd`: refused, the drawn wallpaper shown (`log -s wallpaper` says why).
- `cp /Samples/Pictures/dusk.png /dusk.png`, `wallpaper /dusk.png`: copied to /var/wallpaper/current.png and shown; `setting set desktop.wallpaper /dusk.png`: refused.
- The Samples icon opens /Samples in Files; Enter on a file opens it in its player.
- NetSurf's welcome page searches DuckDuckGo Lite.
