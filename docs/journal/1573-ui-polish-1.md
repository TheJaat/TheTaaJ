# ui-polish-1: a desktop that looks like one - the whole screen, a wallpaper, icons, a start menu, cleaner frames

*Journal entry · TheJat-WSL, 2026-12-27. On `stack-night-3` (767bf285d). `gui::look` (new: the wallpaper, the icon set, the frames, the panel's buttons, the menu's rows, the desktop's icons, the chrome's lettering), `gui::toolkit` (the theme's new colours; `draw_frame`, `draw_task`, `draw_menu_entry` moved to `gui::look`), `gui::desktop` (the slimmer panel, the start button, the menu's search line and rows), `gui::wm`'s tests, `gui::terminal` (the terminal's place and size), `gui::apps` (`icon` and `category` keys, the optional entries), `gui/apps/*.entry` and `gui/apps/optional/*.entry`, the display (`user/src/bin/display.rs`); TheBootloader's `vesa.inc` (BIOS) and `uefi/main.c` (UEFI): the screen's size; TheKernel's `gui-test.sh`, `screen-test.sh`, `check-screen.py`, `deskbench-test.sh`; the Makefile's `EXPECT_SIZE`; docs/using-taaj.md, docs/app-guide.md.*

## Why

The user booted TheTaaJ in VMware and saw a 1024x768 picture in the middle of a bigger black screen: an orange band with "TheTaaJ" in the bitmap font, one "terminal" box in it, the clock, and a navy desk almost filled by the terminal. "Where is the desktop, where is the UI? Have we built it or not?" Everything a desktop needs was there - windows, a menu, a task bar, a file manager, settings - but nothing on the screen said so. This step makes the first screen look and work like a desktop, keeping TheTaaJ's own amber and navy.

## Design

### The whole screen (TheBootloader)

The BIOS loader took the EDID's own size if a mode had it, else 1024x768 - and VMware's video BIOS gives no EDID, so 1024x768 inside a bigger window. Now, in `VesaFindBestSuitableMode`:

- the EDID's size, exactly, wins (as before: a flat panel is sharp only at its own size);
- else the mode with the most pixels no bigger than the EDID's size either way, and no bigger than 2560x1600 (`VESA_CAP_X`/`_Y`; the desktop scales itself past 2560x1440, K124);
- with no EDID, the mode with the most pixels up to 1920x1080 (`VESA_NO_EDID_X`/`_Y`): a VM's window or an unknown monitor is likelier that size than 1024x768;
- if that finds nothing, or only a mode smaller than 1024x768 (an EDID smaller than the desktop's least), 1024x768 as before.

Measured with QEMU's standard VGA: EDID 1500x1000 gives 1440x900; EDID 600x400 gives 1024x768; no EDID (`edid=off`) gives 1920x1080; EDIDs of 1024x768, 1920x1080 and 2560x1600 give exactly those.

The UEFI loader's `ChooseNativeMode` does the same where it can: the EDID's size exactly; else the biggest within the EDID's size and the cap, if bigger than the firmware's mode. With no EDID the firmware's mode stays - a VM's firmware sizes it to its window - unless it is smaller than 1024x768, the least the desktop is laid out for; then the biggest up to 1920x1080. OVMF: EDID 1920x1080 gives 1920x1080; no EDID keeps its 1280x800.

The tests' screens keep their sizes: `qemu-boot.sh` gives every BIOS boot an EDID of 1024x768, and the tests that bring a screen give it a size.

### The desktop (gui::look, the display)

- **The wallpaper**: generated, no file: a diagonal navy gradient with a warm copper glow at the bottom right and a cool blue one at the top left, dithered (a 4x4 ordered dither) so it has no bands. The light theme has its own (cream to pale blue). Made once per screen size and theme, drawn by rows. High contrast keeps its black desk; a wallpaper set by `view`'s `w` (K231) still replaces it.
- **The desktop's icons**: Terminal, Files, Editor, Calculator, Settings, Browser, Writer and Pictures - those in the menu (installed; `DESK_PROGRAMS`: terminal, fileman, edit, calc, settings, netsurf, wordgrinder, view) - in a column down the left, 48-pixel pictures over their names (a dark edge under each letter, so they read on any wallpaper). Double-click opens one (two presses on the same icon within 500 ms); one click chooses it. Super+D chooses the first, if it is on the screen and no window covers it; the arrows, Home and End move; Enter or Space opens; a letter goes to the next whose name starts with it; Escape gives the keys back. A window taking the focus lets the icons go. The screen reader says the chosen icon. The rules are `look::DeskIcons` (host-tested); the display draws.
- **The terminal** opens beside the icons, centred in the room left, 80x24 characters at most (71x24 at 1024x768), not over the whole desk. Its close box (new) puts it away to the task bar: it is the system's shell, ended by its program, never by a click.
- **The icon set**: 21 icons drawn in code (`look::Icon`: terminal, files, editor, calculator, settings, browser, document, pictures, spreadsheet, video, music, cube, clock, calendar, counter, notes, paint, search, mail, app, and TheTaaJ's own mark), each from a few shapes - rounded rectangles, circles, lines - antialiased, at any size, cached per size (`look::Icons`).

### The panel and the menu

- The panel is a slim navy band (40 rows at most, a twelfth of a smaller screen), not amber: the amber is now the accent - the start button, the focused window's title bar, the lit task button's underline.
- **The start button** (TheTaaJ's mark and name, an amber pill) opens the menu, as the name did.
- **The menu**: a search line at its top (what is typed shows there; it searches names and programs, so "fm" finds Files), then each program with its icon and name, the first nine with their digits, the row under the pointer lit, the chosen row amber-edged. Grouped: the system's own first, then by category (accessories, office, graphics, sound and video, internet, games, development, others), a line between groups; the screen reader says each group's name. Up to 24 rows of 32 pixels, as many as the screen holds (21 at 1024x768).
- **The entries**: the system's are named as people say them (Terminal, Counter, Calculator, Files, Settings; the program is still what the menu starts). Three new keys, `icon`, `category` and `terminal` (docs/app-guide.md). The system's optional entries (`gui/apps/optional/`: Editor, Pictures, Paint, Clock, Calendar, Search, Music player, Video player, Browser, 3D demo, and the console programs Writer - WordGrinder -, Documents - docread -, Spreadsheet - sc - and Mail) are shown only when their program is installed (below). `vplay` has none: it needs a file, and the video player opens the file chooser itself.

### Every installed program, with no file rights for the display

The run disk (`make run64`, what the user boots in VMware) puts its programs in `/bin`; the display has no file service, by design, and sees only `/system/bin` through the packages service. So the first shell, as it starts, looks for each optional entry's program where it would find it when typed (/, /bin, /system/bin - `program_path`, as `command -v`) and writes the setting `desktop.installed` (`edit,view,...,wordgrinder,sc`). The display watches it as it watches its other settings, and lists those entries. The setting only makes entries show: `read_installed` keeps only names of the optional entries' programs, and starting one is still the shell's lookup, signature check and manifest grants - a forged setting gives an entry whose program the shell does not find, nothing more. A change makes the menu again from /system as last read (no new read, no rest cut short), at most once in 3 s (`gui::apps::Rebuilds`): changes inside that gap are taken together, the last one applied when it ends.

### Console programs in a terminal of their own

An entry with `terminal yes` is a console program. The display sends its LAUNCH with the name after '+' (`abi::stream::launched_in_terminal`; '+' is never in a name, so a LAUNCH is one kind or the other), and the shell turns it into the line `terminal --run NAME`, run as if typed. `terminal` takes `--run NAME` now: the new terminal's shell is started with those arguments, and once ready runs NAME as a typed line (so its manifest's grants and signature check are as when typed), then stays at its prompt - `docread` and `mail` print how to use them, and the shell is there for `docread FILE`. `exit` closes the terminal, as before.

Measured on the run disk at 1920x1080: `[shell] the menu's optional programs: edit, view, paint, clock, calendar, search, player, video, netsurf, wordgrinder, docread, sc, mail (told)`, the menu 19 entries, the desktop's icons Terminal, Files, Editor, Calculator, Settings, Browser, Writer, Pictures; Browser from the menu opened NetSurf's window on its welcome page, Writer opened a terminal running WordGrinder ("Welcome to WordGrinder! Press ESC to show the menu."). The menu's rows are 32 pixels now, and up to 24 of them (21 at 1024x768), so all 19 show at 1920x1080 without a search.
- **The task bar**: a button per window with its program's icon and title; the window with the keys lit, with an amber underline; the pointer over a button lights it.
- **The clock** says the date (`Saturday 27 December 2026`) in a box under it while the pointer is on it, or after a click (another click hides it).

### The frames

Rounded top corners, a title bar with a soft vertical gradient (amber when focused, slate when not, the title's colour following), the title centred and cut with "..." when long; minimise, maximise and close as small drawn boxes with clear glyphs, the close box red; a 1-pixel edge; and the soft shadow right of and below (K231). `look::draw_frame` replaces `toolkit::draw_frame`.

### The chrome's lettering (one setting)

K272 (the system font) is still pending, so the default is unchanged: the bitmap font. The setting `desktop.chrome-font` chooses the lettering of the panel, the menu, the title bars and the icons' names: `bitmap` (the default) or `truetype` - the built-in DejaVu Sans Mono (`ttf::embedded::MONO`, with `SANS`'s Hebrew and Arabic after it), smooth, at 16 pixels. Watched like the other display settings: `setting set desktop.chrome-font truetype` is seen at once.

### Accessibility and the keys

Every new element works by keys (the start button: Ctrl+Escape as before; the icons: Super+D; the menu: digits, arrows, typing) and is said by the screen reader (the chosen icon, the menu's groups, the menu's rows as shown, digits for the first nine). High contrast draws the panel, the menu, the icons' names and the frames in its black, white and yellow (the theme's new colours each have a high-contrast value, and the toolkit's readability test covers them); the chosen icon has a 2-pixel yellow edge. The magnifier is unchanged.

### The toolkit's stable interface

`draw_frame`, `draw_task` and `draw_menu_entry` were in `gui::toolkit` but in the lock's "not stable" list (window-server drawing): they move to `gui::look`, which is not locked, and leave the list. `Theme`'s new fields are fields (not stable, as before). `gui/tests/toolkit_api.rs` passes.

## Bugs

- **The TrueType chrome drew nothing.**
  - Evidence: the first TrueType screenshot had empty title bars and an empty menu.
  - Cause: `ttf::embedded::SANS` carries only Hebrew and Arabic glyphs; the Latin letters were all missing.
  - Fix: the chrome's fonts are `[MONO, SANS]`, Mono first.
  - Proof: host test in `look::tests` (the TrueType face draws ink); the TrueType screenshots.
- **The optional entries never showed at boot.**
  - Evidence: `[display] menu: /system/bin not listed (no such file or directory): no optional entries`, then a menu of 7 on a disk whose packages in use carry `edit`, `view`, `paint`, `player`.
  - Cause: the packages service answers (`[packages] ready`) before it has mounted the packages in use; the display's first read found no `/system/bin` and counted as read, so the desktop's icons stayed at four until the menu was opened.
  - Fix: while `/system/bin` cannot be listed, the first read is repeated every 2 s, 15 times at most; said once.
  - Proof: the boot log now has `[display] menu: 5 programs in /system/bin`, then `desktop icons: Terminal, Files, Editor, Calculator, Settings, Pictures, Paint` without the menu opened.
- **That retry could wake the display at every tick for good** (found in review).
  - Evidence: `read_menu` set `menu_rest_until = min(rest, now + 2 s)`, which never moves a rest already past; with no names handle, `system_entries` returned before setting one, and after 15 tries `menu_read` stayed false, so the loop's deadline was the next tick forever.
  - Fix: the rest moves forward (`max`), a call during a rest is no try, and after the last try the first read counts as done (the menu is read again as it opens, as before).
  - Proof: read in the code; the boots' logs say the "not listed" line once.
- **An `icon` that is not a plain name dropped the whole entry** (found in review): an entry written with `icon greet.png` - the old docs' example of a key for a later display - left the menu. Now such an icon is passed over and the entry kept (host test in `apps::tests`).
- **The desktop's keys could be taken unseen** (found in review): Super+D chose the first icon under a window, or one cut off a small screen, and keys stopped reaching the window. Now Super+D needs the first icon on the screen and bare, and the arrows count only the icons that fit. A key's release, when its press went to a window before an icon was chosen, now goes to that window (it was swallowed, leaving the key held for the program).
- **The screen reader read menu rows that were not shown**, numbered past 9 (found in review): it reads the rows the screen holds, digits only for the first nine.
- **The BIOS loader had no fallback** (found in review): with an EDID smaller than every mode, no mode was chosen and the boot had no framebuffer. 1024x768 is the fallback again (measured: EDID 600x400 boots at 1024x768).
- **A writer of `desktop.installed` could make the display reread /system again and again** (found in review).
  - Cause: every change cleared the rest between reads (`menu_rest_until = 0`) and read /system at once - up to MENU_PATIENCE (200 ms) each time, in the display's loop; any holder of settings.change (the volume and sound programs' manifests have it) could alternate two values.
  - Fix: the menu is made again from the last read (`menu_source`), never cutting a rest short, and at most once a gap (`Rebuilds`, 3 s; the last value applied at the gap's end, the display woken for it).
  - Proof: host test `installed_changes_rebuild_the_menu_at_most_once_a_gap_the_last_applied`; 6 hand mutants of it killed.
- **Super+D worked under a window covering the screen** (found in review): with a game or `lock` full screen, it chose an icon no one saw; letters and arrows were swallowed and Enter started a program behind it. Now refused while a window covers the screen, the key passed to that window (`look::desk_takes_keys`, host-tested, 2 mutants killed), and an icon chosen before keeps no keys from it.
- **A terminal opened over NetSurf looked see-through** in the run-disk screenshot of WordGrinder - not a bug of the system.
  - Evidence: NetSurf's page showed through the new terminal's whole content, the status line too; a plain second terminal looked the same in one screenshot and solid in the next.
  - Cause: the screenshots were taken during the window's fade-in (K231, 150 ms): the tool's wait after the launch (`~~`, "until the shell has run the line") returned at once, the line having run already. Probes in the display showed the fade's frames at 0, 13, 51 ... 254 of 255, then the last frame at full opacity, the framebuffer's pixel then equal to the terminal's own (`e0e8f0`); a second screenshot of the same moment two seconds on was solid. Frames after a fade are host-tested (`animation::tests::a_frame_draws_over_the_last_outline_and_an_ending_shows_the_window`).
  - Fix: the screenshots wait for `[display] animations ended` after the window opens (as gui-test takes two pictures where a window has just opened).
- **"Calculator" was cut to "Calcu..." under its icon.**
  - Cause: the icon cell was 96 pixels; "Calculator" in the bitmap font is 10 x 12 pixels.
  - Fix: cells 124 pixels wide (`DESK_CELL_WIDTH`), the terminal right of a 140-pixel column.
- **gui64-test clicked beside the terminal after it was dragged.**
  - Evidence: `never saw "asks for attention"` - the click at (600, 500) meant to take the focus from counter landed on the desk.
  - Cause: the terminal now starts at (141, 116) and is dragged to (641, 366); (600, 500) is left of it.
  - Fix: that click, and the mouse report's click, at (800, 500). Also the menu's names in its search checks ("Calculator - chosen Calculator").
  - Proof: gui64-test passed.

Hand mutants: 26 in the new logic - 11 in the first round, then the installed setting's filter, its once-each, its name, its separator, the `terminal` key's value, the menu's row count, and the ABI's in-terminal LAUNCH, then 6 of `Rebuilds` and 2 of `desk_takes_keys`, all killed; the wm test's rows now use `MENU_ENTRY_HEIGHT`, and fail with the old 36. The first 11 (the double press's time, the third press, Left, End, a key that changes nothing, the cells' order, the chrome setting's name, the menu's groups, the optional entries' check, the terminal's place, the menu's rows under its search line), each alone, were killed by the host tests, 3 of them after tests were added for them.

## What is next

- `desktop.installed` is written as the first shell starts: a program installed later (`pkg add` into /bin) shows after the next boot, or at once if its package is in use (/system/bin).
- `docread` has no file chooser: its entry opens a terminal where it says how to name a file.
- The 3D demo (glspin) needs Mesa built (`make mesa64`); not on the run disk measured.
- Packages cannot ship their own icon picture; `icon` names one of the display's.
- K272: when the system font lands, `desktop.chrome-font` could default to it.
- A UEFI firmware that gives no EDID and a mode of 1024x768 or more keeps that mode.
- The Terminal icon opens another terminal; the system's terminal, once put away, comes back by its task button or Alt+Tab.

## Testing note

```
cd gui && cargo test --release        # look's, apps', desktop's, terminal's, wm's tests; the toolkit's lock
cd kernel/abi && cargo test --release # the in-terminal LAUNCH
make netsurf64 wordgrinder64 sc64 docread64 run-disk run-iso64   # then boot the run disk: every app in the menu
make gui64-test                       # the desktop at its new geometry (clicks, menu, frames, pixels)
make screen64-test                    # 2560x1600, the virtio GPU, two monitors: the panel's colours
make boot64-test quickboot64-test     # the terminal's 71x24, the screen check
make boot64-uefi-test mode64-test
```

By hand: boot in VMware (BIOS) - the screen fills the window, up to 1920x1080 - and in QEMU with `-vga none -device VGA,edid=off` (BIOS: 1920x1080) and with OVMF (1280x800, the firmware's). `setting set desktop.chrome-font truetype` changes the chrome's lettering at once, `bitmap` back. Super+D, the arrows and Enter open a desktop icon; a double-click does too.

Reviewed: an independent read of the whole diff (TheTaaJ, TheKernel, TheBootloader); its eight findings fixed as listed in Bugs, but the covered-icon case is handled by refusing Super+D rather than by moving windows.
