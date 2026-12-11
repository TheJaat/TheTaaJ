# desktop-19: the display's own state survives its restart, and kept windows draw again (K204's rest)

*Journal entry #NNN · MaK-WSL/sched (Track B), 2026-12-11, for the desktop lane (Track F's files: see "For Track F"). Stacked on `desktop-18`. TheKernel: `desktop-19` (the gui test only). Development only: boot tests for the night.*

## Why

K204 (desktop-3) keeps every program's window in the display's hold, so a display that crashes and is started again gives them back. desktop-16 added the wallpaper and each window's desk. Two things were still lost, found in desktop-3's "What is left" and by reading the code. Every branch was searched first for K204 and K146 work: desktop-3 and desktop-16 are the only ones, and nothing else touches these.

1. **The display's own state.** A new display starts with high contrast, the light theme and the screen reader off, zoom 1, pointer acceleration 1 and the first desk shown. So a crash silently took high contrast and the screen reader away from a user who needs them. It also reset a pointer the user had slowed or sped up, and the desk they were on. (Reduce motion is kept in settingsd already: desktop-18.)
2. **Kept windows were asked to draw again by a stand-in.** The display sent each kept window `Contrast(false)`. Only `taaj::app`'s programs draw everything on that. edit, counter, ime and browse did their own thing with it or nothing at all. And a program that had high contrast on was told it was off.

## What it is

### The session in the hold

- **`gui::desktop::Session`** (new, host-tested) holds contrast, light, reader, zoom, acceleration and the desk shown. `write` gives five bytes: `SESSION_VERSION` (1), the switches (bit 0 contrast, 1 light, 2 reader), zoom (1 to `ZOOM_MAX`), acceleration (0 to `ACCEL_MAX`), and the desk (below `DESKS`).
  - `read` gives None for anything else: another version, a stray bit, a value out of range, or another length.
  - `ACCEL_MAX` must equal `abi::display::ACCEL_MAX` and `input`'s `Acceleration::MAX`. display.rs checks that at compile time.
- **display.rs:**
  - `keep_session` leaves the session in the hold under `display.session` (not under `window.`, so `restore_windows` never takes it). It runs at each change: `set_contrast`, `set_light`, `set_reader`, `set_zoom`, the ACCEL command (the level is now also a field of the server, `acceleration`), and a desk switch (`Decision::Desk`).
  - **`restore_session`** runs first at start, before the window manager's `Reset`.
    - It reads the session. If it can't, it logs "the kept session cannot be read: let go, starting afresh" and starts as before.
    - Otherwise it turns on what was on, through the same setters (so the theme, backdrop and animations follow), and switches to the kept desk.
    - The window manager's `Reset` now carries the desk shown, not 0. The manager already switches to it (`gui::wm`).
    - Zoom and acceleration are set once the mouse exists, a few lines later.
    - Log: `[display] session kept across the restart: contrast 1, light 0, reader 0, zoom 1, acceleration 0, desktop 1`.
  - **The screen reader after a restart:** it is on again at once, but its voice is the terminal's, which opens its window again a moment later. Words said in between are not heard. The first thing said after the terminal is back is.

### `Event::Redraw`

- **`Event::Redraw`** is new, **window event 20**. 19 is `SpeakAfter`'s on reader-queue-1 (not merged), so 19 is left to it. I checked every branch on origin: none uses 20. It has no body, so a byte after it reads as None. It is host-tested in `every_event_goes_there_and_back` and `a_broken_event_is_none`.
- **`restore_windows`** now sends each kept window every setting the new display has, on or off (`Contrast`, `Light`, `Reader`), then `Redraw`. All of them are sent, not only those that are on: the program may have had one on with the old display, and if the session could not be kept, the new display's may differ.
- **Who draws on it:**
  - `taaj::app` (`AppEvent::Theme`, which its applications already answer by drawing everything: calc, fileman, settings, view and the rest);
  - edit, counter, ime and browse, each by hand.
  - `taaj::app` no longer reports `Theme` for a `Contrast` or `Light` it already has. Without that, a restored window would draw three times.
  - A program that doesn't know `Redraw` ignores it, as an unknown event is ignored, and shows the kept pixels until it draws next.

### The gui test (TheKernel, `kernel64/scripts/gui-test.sh`)

The crash step now turns high contrast on just before `display crash` (with `~`: once the shell has run it), then turns it off again right after the restart, so what follows is drawn as before.

Before that line is typed, the focus is put on the terminal on purpose, not left to luck (the coordinator's review). Counter's window is kept as 6, so the terminal's new window is 7: a new display numbers past the windows it took back (`open_as`). Two Alt+Tabs go to 6, then to 7, waiting for `focus: window 7 "terminal"`, a line no earlier step makes. The terminal taking the focus when it opens is not logged, so that line is the only proof. After the boot, the test fails with a clear message:
- if the terminal's window after the restart is not 7;
- if the terminal never got the focus, or got it only after counter had already heard high contrast go off.

It checks:
- the session line, with contrast 1 and the acceleration the test set at its start: 0 on x86_64; AArch64's tablet keeps 1;
- after the restart, `[counter] high contrast on` (told the kept state), `[counter] asked to draw again` (`Redraw`; this replaces the old check on "high contrast off", which was the stand-in), and `[counter] high contrast off` (the off typed after).

A latent bug this also fixes: the test sets acceleration 0 at its start, because the PS/2 pointer lands to the pixel only then. A display restarted mid-test used to come back with acceleration 1, so any pointer step after the crash would have missed. None does today.

## Bugs

- **High contrast and the screen reader were lost on a display crash** (the reason for this branch, above): found by reading `restore_windows` and the display's start. Fixed by the session in the hold. The proof is host tests now, and the gui test's check at the night run.
- **A restored program that had high contrast on was told it was off** (`Contrast(false)`, the stand-in for "draw again"). With nothing kept, that was at least true of the new display; with the session kept, it would have been wrong. Fixed: the real state is sent, and `Redraw` asks for the drawing.
- **The pointer's acceleration reset to 1 after a restart**, a latent problem for gui-test (above). Fixed by the session.

## How I checked it

- `cd gui && cargo test`: 182 pass in the library (desktop-18 had 181: one new, none lost), plus 1 and 4 in the other targets.
  - New: `a_kept_session_reads_back_and_nothing_else_does`. Every combination of values goes there and back (2 × 2 × 2 × 3 × 4 × 4); each byte out of range, a short, a long and an empty one read as None.
  - Extended: `every_event_goes_there_and_back` (`Redraw`, and that it fits in one byte) and `a_broken_event_is_none` (`Redraw` with a byte after it).
- The user programs build for x86_64, all of them. On AArch64 these build: display, edit, counter, ime, browse, calc and fileman.
- `bash -n` on gui-test.sh.
- Not run: any boot (development only). See the testing note.

## Not done

- **The shown desk's windows and the zoom are not in a boot check:** the gui test checks contrast and acceleration only, as the other settings change pixels the later checks count on.
- **desktop-16's two proposed checks** (the wallpaper and a window's desk across the crash) are still not in the test. They move pixel checks, as desktop-16's journal says.
- **The terminal's scroll-back after its own restart** is K115's, not the display's.
- **More than 32 windows**, and an overflow menu for the task bar.

## For Track F (the desktop lane's files changed here)

Nothing of Track F's changes without saying so here. The files touched:
- `gui/src/protocol.rs`: `Event::Redraw`, event 20, and its tests.
- `gui/src/desktop.rs`: `Session`, `SESSION_VERSION`, `ZOOM_MAX`, `ACCEL_MAX`, and the test.
- `user/src/bin/display.rs`:
  - `SESSION_KEPT`, the `acceleration` field, `keep_session` and `restore_session`;
  - a call to `keep_session` in each setter and in `Decision::Desk`;
  - `restore_windows` sends the state and `Redraw`, not `Contrast(false)`;
  - `Reset` carries the desk;
  - the kept zoom set after the mouse exists.
- `user/src/app.rs` (`Redraw`; a Contrast or Light it already has is not a `Theme`). `user/src/bin/edit.rs`, `counter.rs`, `ime.rs`, `browse.rs`: a `Redraw` arm each.
- TheKernel's `kernel64/scripts/gui-test.sh`: the crash step and its checks.
- Docs: chapter 15's paragraph, and MaK-WSL's desktop row in who-does-what.

## For the coordinator

- Merge after `desktop-18`, with TheKernel's `desktop-19` (stacked on desktop-18's kernel, 28e06bb; it changes only gui-test.sh).
- With reader-queue-1: `SpeakAfter` is 19 and `Redraw` is 20. Both can be added to `a_broken_event_is_none`'s and `every_event_goes_there_and_back`'s lists without a clash. Any program match that lists events gains both arms.

## Testing note

- `cd gui && cargo test`: 182 + 1 + 4 (the session kept and read back, `Redraw` there and back).
- **For the night: `make gui64-test` and `make aarch64-gui-test`.** The crash step turns high contrast on, crashes the display, and turns it off. Look for:
  - `[display] session kept across the restart: contrast 1, light 0, reader 0, zoom 1, acceleration 0, desktop 1` (acceleration 1 on AArch64);
  - then `[counter] high contrast on`, `[counter] asked to draw again` and `[counter] high contrast off`.
- The focus is put on the terminal (window 7) by two Alt+Tabs before `display contrast off` is typed. If that ever fails, the test says so: "the terminal did not get the focus after the restart..." or "...is not 7".
- By hand: `make run64`, then `display contrast on`, `counter &`, Alt+Tab back, `display crash`. The desktop comes back in high contrast, with counter's window drawn in it.
