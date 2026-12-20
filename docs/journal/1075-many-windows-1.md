# More windows, and the task bar's "+N" when they do not fit (many-windows-1, K233's rest)

## Why

K233's journal (entry 585) left "more windows; the task bar when they overflow" open. The display refused a 33rd window outright (`Refusal::Full`, `WINDOWS_MAX = 32` in `gui/src/desktop.rs`), and every window it did take got a task bar button however many there were: 32 windows on a 1024-pixel screen made buttons 14 pixels wide, too narrow for a title or even its number, and too narrow to hit with any confidence. Someone with many terminals, editors and file windows open ran into both: the limit, and a bar they could not read.

## What changed

- **`WINDOWS_MAX` 32 -> 128** (`gui/src/desktop.rs`). What bounds it was read, not guessed:
  - The display waits on every window's channel in one `OBJECT_WAIT_FOR`, beside its own fixed waits and the file choosers', and the kernel takes at most `abi::WAIT_HANDLES_MAX` = 256 handles in one wait. 12 + 128 + 4 = 144. `display.rs` now checks the sum when it is built (`const _: () = assert!(...)`), so a later rise past what the wait takes cannot build.
  - Memory: each `Client` holds its key events that found the window's queue full (64 x 24 bytes), so about 1.6 KiB a window and 200 KiB for 128, in `Server` on the display's main stack - an 8 MiB stack by default (`abi::stack::DEFAULT`; display asks for no other size). `Desktop`'s windows array grows by the same factor of four, a few tens of KiB.
  - Window ids are `u32` (`desktop::Id`), allocated by counting; nothing keeps a 32-bit mask of windows. No ABI, no protocol and no message changed: the window manager (`wm`) and display share `gui::desktop`, and both take the new limit at once.
- **The task bar overflows** (`Desktop::tasks`, the new `task_overflow` and `task_hidden`, and a private `TaskLayout` all three read):
  - While every window gets a button at least `TASK_MIN` (60) pixels wide - its number and a few letters - nothing changes: the same widths and gaps as before.
  - Past that, the bar is cut into places `TASK_MIN` or wider, 8 apart. All but the last are buttons for the lowest-numbered windows; the last says `+N`, the number of windows with no button.
  - **The focused window always has a button**: if it is not among the first, it takes the last place before `+N`, and the window it replaces joins the hidden ones. The hidden ones stay in number order.
  - **A press on `+N` acts as the button of the next hidden window**: the first numbered after the focused window, round to the first. It is raised and focused, or brought back if minimised, exactly as its own button would. Pressing again and again goes round every hidden window by number.
  - The `wm` turns `pointer`'s Response into decisions it already has (Raise, Focus, Restore), so `+N` works whether display or a window manager decides - no new decision.
- **display.rs:** `+N` drawn with `draw_task` in the last place, marked (as a button is) when any hidden window asks for attention (K126). A hidden window's minimise and restore animations go to and from `+N` instead of shrinking into its own frame. Every focus change already damaged the whole bar (`give_focus`), so the swap in the last place is always redrawn.

## Bugs

1. **The display's wait list could overflow its array (on main).** Evidence: reading `display.rs` for what bounds `WINDOWS_MAX`. The array was `FIXED + WINDOWS_MAX + CHOICES_MAX` long with `FIXED = 10`, and its comment counted "two each for the two settings watched". The loop waits on three: reduce motion, the screen-off time, and the volume (added since). That makes six fixed waits plus up to two for each setting, 12. Cause: the volume setting's watch added two waits without changing the constant. Failure: with all 32 windows open, the four choosers waiting and all three settings mid-read, the 47th `wait_on` writes past the 46-entry array - an index panic, and the display (the whole desktop) restarts. Fix: `FIXED = 12`, moved out to module level with its count written out, and the compile-time check against `WAIT_HANDLES_MAX`. Proof: by reading - the three `watched.waits()` loops each give at most two handles (`settings.rs`: the answer, then the changes). No boot can line all of them up at once on purpose.
2. **My first `+N` brought forward the lowest-numbered hidden window, which would have bounced between two windows** (found in my own review before any test ran). With windows 1-12 and seven places, pressing `+N` focuses 7, which takes the last place; 12, the window it replaces, goes behind `+N`. Pressing again then focuses the lowest hidden window, which is 8 - but from 8 the next press would find 7 hidden again, and go back to it. Fix: the next hidden window *after the focused one*, round to the first. Proof: `plus_n_shows_every_hidden_window_in_turn` presses six times and requires 7, 8, 9, 10, 11, 12, then 7 again.

- **Found after pushing, by an independent review: raising the limit to 128 overran the display's queue for a new window manager's Hello** (`wm_held`, 64 reports, sized for 32 windows): past about 95 windows a restarted manager's copy lacked some. Fixed in many-windows-2 (`WM_HELD`, sized from `WINDOWS_MAX` with a compile-time assert); see its Bugs.

## Tests

- `cd gui && cargo test`: 255 pass (was 251). The names of every test before the change are all still there (compared).
  - `many_windows_share_the_task_bar` (changed): eight windows on a 1024-pixel screen all get buttons at least `TASK_MIN` wide, inside the bar, apart, with no `+N`.
  - `windows_beyond_the_bar_go_behind_plus_n` (new): 128 windows - seven buttons and `+121`, all inside the bar and apart; the first six by number, then the focused one; the rest by number behind `+N`; a 129th refused with `Refusal::Full`.
  - `plus_n_shows_every_hidden_window_in_turn` (new): pressing `+N` focuses each hidden window in turn, gives it a button, damages the bar, and wraps.
  - `a_minimised_window_behind_plus_n_comes_back` (new): a press restores it.
  - `a_narrow_screen_overflows_sooner_and_stays_inside_its_bar` (new): 400 pixels wide, two places (the focused window's button and `+2`); 320 wide, one place only - `+3` fills the bar.
  - `there_is_room_for_so_many_windows` (unchanged): now opens 128 and refuses the next.
- `cargo clippy --release --bin display`: no warning that was not there before (compared with the base, warning by warning). `wm` and `init` build.

## What is still missing

- **A list behind `+N`.** Pressing it shows the hidden windows one at a time. A menu of all of them, chosen with the keys as the program menu is, needs the window manager to tell the display that a list is open: a new `Decision` in `gui::wm` (and in `wm`'s and display's handling). That is a protocol change between the two, so it was left for a step of its own.
- Below two places (a bar narrower than 128 pixels - a screen under about 400 wide), `+N` is all there is, and the focused window too is behind it. Alt+Tab and `+N` still reach every window.
- Not booted: the hand steps below and gui64-test are its first run.

## The goals

The desktop no longer stops at a number most people will reach with a day's work, and the bar stays readable and easy to hit however many windows are open. The limit is now tied to what the kernel's wait can take, checked when the display is built instead of failing at run time. No ABI, protocol or test script changed.

## Testing note

- **gui64-test** (and aarch64-gui-test): unchanged scripts. They open a few windows, so they check that the bar looks and behaves as before (no `+N`); a regression in the task bar's layout or presses shows there.
- **By hand, `make run64`:** open nine or more windows from the menu (terminals and counters) on a 1024x768 screen.
  1. Expect seven or eight buttons, then `+N` with the number of windows with no button. The focused window's button is always in the bar.
  2. Click a window whose button is hidden (or Alt+Tab to it): it takes the last place before `+N`.
  3. Press `+N` repeatedly: each hidden window comes forward in turn, by number, and then the first again.
  4. Minimise a window whose button is hidden: it shrinks towards `+N`. Pressing `+N` until its turn brings it back.
  5. Close windows until all fit: `+N` goes, and the buttons widen again.
