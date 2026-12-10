# desktop-16: what a display restart lost - the wallpaper, and the windows' desktops (K231, K233)

*Journal entry #NNN · MaK-WSL/desktop (Track F, the night of 2026-12-10: development only). Stacked on `desktop-15`. Boot tests: for a night test.*

## What was missing

A display that crashes is started again, and K204's hold gives it back every program's window, so the programs never know. Two things didn't come back:
- **the wallpaper** (desktop-13's Limits): the desk showed the gradient until a program gave the picture again, and the program that gave it has usually ended;
- **each window's virtual desktop** (desktop-4's "what is left"): every kept window came back on the desktop being shown.

Every branch was searched first, for K231's transparency and animations and for these two. None had begun them.

## What changed

- **The wallpaper in the hold:**
  - When a wallpaper is set, the display keeps its sides (8 bytes) and a copy of its memory's handle in the hold, under `wallpaper`. That name isn't under `window.`, so `restore_windows` never takes it for a window.
  - When it is taken away, the hold forgets it.
  - **A display started again** (`restore_wallpaper`, after `restore_windows`) takes it and checks it as a program's is: both sides within SIZE_MAX, and memory holding that many pixels. It maps the memory and shows the picture, logged as `[display] wallpaper WxH kept across the restart`. One that can't be used is let go and logged, and the gradient shows.
- **A window's desktop in its kept bytes** (`gui::desktop::Kept`, `Window::kept`):
  - The desk goes in byte 13's third and fourth bits, beside minimised (first) and motion (second). Four desks fit in two bits.
  - A display from before this wrote 0 there and reads as the first desk, as every window came back before. A value past DESKS also reads as the first.
  - `restore_windows` sends a kept window to its own desk when that isn't the one shown, and tells the window manager its desk in `Existing` (until now, always the shown one).
  - A window sent to another desk (`Decision::SendToDesk`) is kept again, so the hold has its new desk.

## Bugs

None found: it built and passed its host tests at the first try.

## Limits

- **The shown desktop itself** isn't kept: a display started again shows the first desk, with each window on its own.
- **The wallpaper is kept in memory, not on the disk:** a boot starts with the gradient. Keeping it across boots is the settings' store (another lane's).
- **Transparency and animations (K231)** are still to come.

## Testing note

- **Host:**
  - `cd gui && cargo test`: 173 + 4 passed. `a_kept_window_reads_back_as_it_was` now also checks the desk: written, read back with minimised and motion beside it, and an older display's bytes reading as the first desk.
  - `make unsafe-check`, which builds the x86_64 and AArch64 programs: passed.
  - `tools/lanes-check.py` passed; `tools/ready-check.py` gave only "want exactly one journal", as every stacked branch does.
- **For a night test:** gui-test's display-crash step (K204) could check both:
  - set a wallpaper before the crash, then require `[display] wallpaper ... kept across the restart` after it;
  - send counter to desktop 2 (Ctrl+Alt+Shift+Right) before the crash, then require its window to be kept on desktop 2.

  It isn't added tonight (development only). It would also move the wallpaper step from the end of the boot to before the crash, so the window-number and pixel checks need a look then.
