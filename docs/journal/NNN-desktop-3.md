# Windows that outlive the display, and 32 of them (desktop-3, K204)

*Journal entry #NNN · MaK-WSL/desktop, 2026-12-08, the user's overnight order ("complete all the smaller gaps"): the first two gaps of the desktop lane - K204, the display's windows survive its restart, and more than 8 windows.*

## What was missing

- **A display that crashed took every window with it.** init started it again (K144), and the terminal opened its window again on its own (K115), but every other program - counter, calc, the settings, the file manager - got "peer closed" on its window's channel and ended. K146 (entry 300) gave services a hold, where the file service keeps its open files across a restart; the display had none. Split from K146 as K204.
- **Eight windows at most.** `gui::desktop::WINDOWS_MAX` was 8: a ninth program was refused "no room for another window".

## What was done

### K204: the windows kept in the display's hold

- **`display.service`** is granted `crashes` (its crash record, K148) and `hold` (K146): `Hold::find` looks for the hold right after the first one-page memory object among the startup handles, which is the crash record. The display's startup handles 9 and 10.
- **What is kept** (`Server::keep_window` in `display.rs`): for each program's window, under the name `window.ID`, its channel and its pixels' memory object, and 14 bytes and the title - its size, where its frame is, whether it may be closed and whether it is minimised (`gui::desktop::Kept`, little-endian, host-tested). It is kept when the window opens, and kept again when it is resized (new pixels), given a new title, placed, moved at the end of a drag, minimised or restored. It is forgotten when the window closes.
- **The terminal's window is not kept.** The terminal opens a new one by itself and shows its text again (K115); keeping its window too would have shown it twice.
- **What a new display does** (`restore_windows`, right after it tells the window manager `Reset`): each kept window is taken, its memory checked to be big enough for its size, mapped read-only, and put back with `Desktop::open_as` under its old number and in its old place (minimised again if it was). The window manager is told `Existing`, as when the window manager itself is restarted. The program is sent `Event::Contrast(false)`: every program built on `taaj::app` draws itself again when its colours change, and a new display starts with high contrast off. Until then its pixels are shown as they were. The log says `[display] window 6 "counter" kept across the restart: 240x110 at (328, 278)`.
- **A kept window that cannot come back** (its data unreadable, its memory too small, no free slot, its number taken) is let go: its handles are closed and its program sees its window closed, as before K204.
- **`taaj::window`** gives the server its pixels' handle with `DUPLICATE` as well as `READ`: the hold copies the handles it keeps (`rights_of`), and a handle without `DUPLICATE` cannot be copied. The server still only reads.
- **`display crash`** (new, a test, through the terminal's link as `abi::display::CRASH`): the display ends with code 1 after the batch it is in, and init starts it again.

### Sixteen startup handles

The display had 8 startup handles, the most a process could be given (`abi::SPAWN_HANDLES_MAX`). Entry 352 met the same wall and moved the voice to the terminal, rather than change a kernel interface for one handle. K204 needs two, and the hold must be a startup handle (init gives it before the service runs), so the limit is now **16**. It is the same constant as `process_wait`'s limit, and both only got wider: a program passing 8 or fewer is unchanged. `servicefile` allows 16 grants. `taaj::spawn`'s arrays are sized by the constant.

### 32 windows

- `WINDOWS_MAX` is 32. The arrays it sizes - the desktop's windows, the display's clients, the handles the display waits on (6 of its own and 32, under `WAIT_HANDLES_MAX`'s 256) - follow it. The window manager's protocol names windows by `Id` (a u32) and carries no array.
- **The task bar's buttons:** with 32 windows, 31 gaps of 8 pixels took 248 of the bar's pixels. The gaps now narrow with the count: at most a quarter of a button's share. 32 buttons on a 1024-pixel screen are still wide enough to press, and apart. Host-tested (`many_windows_share_the_task_bar`), as is the 33rd window's refusal.

## Bugs

1. **`display.service` could not be given its hold: "more than 8 grants".**
   - **Evidence:** `user/build.rs` stopped the build: `user/services/display.service, line 0: more than 8 grants`.
   - **Cause:** the display already had 8 startup handles, the most a process could be given.
   - **Fix:** `abi::SPAWN_HANDLES_MAX` 16 (above); servicefile's limit and message follow it.
   - **Proof:** the build reads every service file; servicefile's tests (11) pass, with 16 grants read and 17 refused.
2. **The first boot test typed `display crash` into counter.**
   - **Evidence:** `gui64-test` failed: "counter was told Enter came up, but its down went to the terminal (K116)". The log showed counter getting `d`, `i`, `s`, `p`, ... and the display never crashing.
   - **Cause:** the test's own steps. A new window takes the focus, so the keys typed after `counter &` went to counter.
   - **Fix:** Alt+Tab back to the terminal, waiting for `focus: window 1`, before typing.
   - **Proof:** `gui64-test` passed.
3. **A kept window's pixels could not have been kept** (found while writing it, before any test). The hold copies each handle it keeps with `rights_of`, which needs `DUPLICATE`, and the client gave the display its memory with `READ | TRANSFER` only. Fixed in `taaj::window` (above).

## What is left

- **A program not built on `taaj::app`** does not draw again on `Contrast`. Its window comes back with the pixels it had, which are right until it draws next. `view` and the C programs' windows are such.
- **The terminal's text comes back, its scroll-back does not** (K115's).
- **Windows past 32**, and the task bar's buttons when there are many: the buttons get narrow, and there is no overflow menu yet.

## Testing note

- `cd gui && cargo test`: 134 tests, among them `a_kept_window_reads_back_as_it_was` and `many_windows_share_the_task_bar`.
- `cd servicefile && cargo test`: 11 tests.
- `make gui64-test` (and `make aarch64-gui-test`) ends with a counter opened, `display crash`, and Alt+Tab and `+` into the kept window. Look for:
  - `[display] asked to crash: ending, for init to start it again`
  - `[init] display ended with code 1 - restarting it`
  - `[display] window 6 "counter" kept across the restart: 240x110 at (328, 278)`
  - `[term] the display was replaced`
  - then `[counter] high contrast off` and `[counter] key +`.
- The windows' picture is now `build/gui64.log.end.ppm`, taken before the crash.
- By hand: `make run64`, `counter &`, Alt+Tab back to the terminal, `display crash`. counter's window comes back where it was, and its count goes on.
