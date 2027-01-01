# The list behind the task bar's "+N" (many-windows-2, K233's rest)

## Why

many-windows-1 put a `+N` button in the task bar's last place once the buttons would be narrower than 60 pixels. Pressing it brought the hidden windows forward one at a time, so finding one of twenty meant pressing up to twenty times. Its journal left "a list behind `+N`" open, because the window manager would have to tell the display that a list is open: a new decision. The window server (`display`) and the window manager (`wm`) talk over `gui::wm`'s `Report` and `Decision`, which live in `gui/` (the desktop lane, MaK-WSL's), not in `protocols/`. So the message could be added here, with no IDL change and nothing of TheJat-WSL's touched.

## What changed

- **The list's model, in `gui::desktop`.** It sits beside the menu's, and both the manager's copy and the display's run it:
  - `set_task_list(open)`: opens only while some window has no button. Opening chooses the first row.
  - `task_list_open()`: true only while the flag is set and `+N` exists.
  - `task_list()`: the rows, each hidden window by number, laid out from `task_list_shape()`.
  - `task_list_area()`: the rectangle the open list covers.
  - `task_list_pick(id)`: closes the list and brings the window forward. A minimised window is restored; any other is raised and focused. It is never minimised, unlike a press on the focused window's own button.
  - `task_list_step(by)` and `task_list_chosen()`: the display's keys.
  - `task_list_rows()`: the rows per column, the step for Left and Right.
- **The layout has no scrolling.** It uses the rows that fit under the panel, then more columns to the left of `+N`, as many as the screen's width takes. Its right edge is at `+N`'s and it never goes off the left edge. A scrolled list would need the display to tell the manager where it had scrolled, or the two would disagree about which row a press hit. Rows past what the screen holds are left out, and Alt+Tab still reaches those windows. On 1024x768 that is about 26 rows by 5 columns, 130 rows, more than the 121 windows that can be behind `+N` at the 128-window limit.
- **The pointer, in `Desktop::pointer`, which runs in the manager:**
  - A press on `+N` opens the list. It no longer cycles through the hidden windows.
  - While the list is open, any press closes it. A left press on a row first brings that window forward. A press on `+N` only closes it.
  - The hover sent to motion-tracking windows is held back while the list is open, as it is while the menu is open.
- **The list closes when what it shows changes:** a window opened (`open`) or closed (`close`), the desktop switched (`switch_desk`), a window sent to another desktop (`send_to_desk`), or the focus moved from outside (`focus_on`). The damage then covers where the list was. Both copies run these same calls, so they stay in step without a message for each case.
- **`gui::wm`:**
  - `Decision::TaskList { open }` is new, kind 17. The manager sends it when a press opens or closes the list, before the Restore, Raise and Focus that follow, so the server draws what the list covered as the chosen window comes up.
  - `Shortcut::Pick(Id)` is new, kind 16. Its window number follows the usual three bytes, so the server picks by window and not by row: a list that changed in between picks nothing wrong. The manager acts on it only if its own list shows that window.
  - `Shortcut::Dismiss` now closes the list as well as the menu, and `Shortcut::Menu` closes the list before it opens the menu.
  - The pointer report's decisions moved into `Manager::follow`, which the pick uses too.
- **`display`:**
  - It applies `TaskList`, logging `[display] window list opened: N window(s) - titles` or `... closed`, and the screen reader says how many and the first row.
  - It draws the rows over the windows as task bar buttons (`draw_task`). The chosen row looks like the focused button, and a window asking for attention is marked as its button would be.
  - Its keys, while the list is open:
    - Up and Down move the chosen row, round, held keys repeating; Left and Right move a column's worth of rows.
    - Enter sends `Pick` with the chosen window.
    - Any other key sends `Dismiss` and reaches no window, as with the menu. A bare modifier (Shift, Ctrl, Alt, Super) closes nothing.
  - The list's area counts as "something over the windows", so a damaged area under it is drawn whole, not copied from a window.
- `task_overflow()` now returns `(Rect, usize)`. Its third value, the next window in the cycle, has nothing to do now that a press opens the list.

## Bugs

None found in testing. My own review caught one in the design before it was built: a bare modifier key, Shift for example, would have counted as "any other key" and closed the list. The display reads modifier presses through `system_key` too. Modifiers are now let through without closing, as the menu does.

Found by an independent review of the pushed branch (2026-12-18), fixed in a second commit on it:

- **The two copies of the list could disagree, and the keyboard was then trapped.** *Evidence:* the review's trace through display.rs's key branch, `close()` and desktop.rs's `drop_task_list`. *Cause:* each copy closes its own list when the windows change, telling no one, and the server closes a window locally before it reports `Closed` to the manager. "+N" pressed as a program ends: the manager opens its list and decides so; the server closes the window (its list not open yet), then opens its list as decided; the manager hears `Closed` last and drops its own. The server's list is then open with the manager's closed - every key went to the list, Escape's `Dismiss` changed nothing at the manager and so decided nothing, and Enter's `Pick` found no list there. The same after a `Pick` of a window the manager's list no longer showed; only a click on another window (a focus change) got out. *Fix, both ways:* the manager answers every `Dismiss` that closed no menu, and every `Pick` it could not carry out, with `TaskList { open: false }` (harmless when the server's is closed: `show_task_list` says nothing when nothing changed); the server closes its own list as it sends `Dismiss` or `Pick`, and on any press of the pointer while it is open, as the manager's copy does - so a list open only at the server is put away by the next key or click whatever the manager knows. *Proof:* `a_window_closed_as_the_list_opens_leaves_no_list_open_at_the_server_alone` plays the race with both copies (a manager and a server-side `Desktop`) for Escape and Enter; with either half of the manager's fix taken out it fails (two mutations, both caught). `a_window_closed_after_the_list_opened_closes_both_copies` checks the other order agrees by itself.
- **A restarted window manager lost windows once about 95 were open.** *Evidence:* the review: on Hello the display sends a Reset, an `Existing` a window, a `Motion` a window that asks for every move and the focus at once - up to 2 x 128 + 2 = 258 reports - into a channel of 32 and `wm_held` of 64; past that `Held::send` drops the newest. *Cause:* `wm_held` was sized when there were at most 32 windows (66 reports at most); many-windows-1 raised the limit to 128 and left it. *Fix:* `WM_HELD = 2 * WINDOWS_MAX + 16` (272 reports of 32 bytes, about 11 KiB in the display's state), with a compile-time assert that a whole Hello fits even when the channel is full. No other report to the manager goes out in a burst that grows with the windows (every other `tell_wm` is one report per event; checked). *Proof:* by reading and the assert; no boot restarts the manager with 128 windows open.
- **A key's release reached the window its press never did.** *Cause:* while the list was open only presses were held back, so Enter's release after a `Pick` went to the window just brought forward. *Fix:* the keys whose presses the list took are noted (`list_took`, a bit a code below 512) and their releases held back too, open or closed since. The display's own modifier state is kept before this, so nothing it tracks is lost.

## Tests

- **gui:** 261 host tests pass (255 on many-windows-1): 6 new desktop tests replacing its 2 cycling ones, and 2 new wm tests.
  - `plus_n_opens_the_list_of_the_windows_with_no_button`: the rows are the hidden windows by number, under the panel, right-aligned to `+N`, damaged on open. A press on a row focuses that window, gives it a button, closes the list, and damages its area.
  - `a_press_outside_the_list_or_on_plus_n_only_closes_it`: the press reaches no window. `+N` toggles the list, and reopening chooses the first row again.
  - `the_keys_choose_a_row_round_and_enter_brings_it_forward`: steps wrap both ways. A pick with the list closed, or of a window not in it (the focused one), does nothing.
  - `the_list_closes_when_its_windows_change`: a window closed, one opened, `focus_on`, `send_to_desk` and `switch_desk` each close the list, with damage. It is not reopened by itself, and cannot open once every window has a button.
  - `a_minimised_window_in_the_list_comes_back`: picking it restores it.
  - `a_long_list_takes_columns_to_the_left_and_stays_on_the_screen`: 128 windows give several columns, inside the screen, no two rows overlapping. Right moves to the row beside.
  - wm: `plus_n_opens_the_list_and_a_row_brings_its_window_forward` gives `TaskList{true}`, then `TaskList{false}, Raise, Focus`. `the_server_picks_by_number_and_escape_or_the_menu_closes_the_list` checks that Pick acts only on a shown window, and that Dismiss and Menu close the list first. The new decision and shortcut round-trip in `every_*_comes_back_as_it_went`.
- `cargo clippy --release --bin display --bin wm`: no errors, 20 warnings before and after. `init` builds.

## What is still missing

- Rows past what the screen holds (more than about 130 hidden windows on a small screen) are not in the list; Alt+Tab reaches them.
- The list closes when a window opens or closes rather than updating in place. That is simpler and keeps the two copies in step, but it can close under a slow chooser.
- Not booted: gui64-test and the hand steps below are its first run.

## The goals

With many windows open, any of them is two presses away (`+N`, then its row) or a few keys, not a long walk through them one at a time. The window manager still decides, and the display only draws and keeps the chosen row. The new message lives in the desktop's own crate, beside the menu's, with no IDL change.

## Testing note

- **gui64-test** (and aarch64-gui-test): unchanged scripts that open a few windows, so `+N` never appears there. They check that the task bar, the menu and presses behave as before.
- **By hand, `make run64`, 1024x768:** open nine or more windows from the menu (terminals, counters).
  1. Press `+N`. A list opens under it with the windows that have no button, by number, the first outlined. The log says `[display] window list opened: N window(s) - ...`.
  2. Press Down and Up: the outline moves, wrapping at both ends. Press Enter: that window comes forward with the focus and takes the last place before `+N`, and the list closes.
  3. Open the list and click a row: the same. Open it and click outside, or on `+N`: it closes, and nothing else happens.
  4. Open it and press Escape, or a letter: it closes, and no window receives the key.
  5. Minimise a window whose button is hidden, then open the list and choose it: it comes back.
  6. With the list open, close a window (from a terminal, `exit`): the list closes.
  7. Open many more windows, about 40: the list takes several columns to the left of `+N`, inside the screen, and Left and Right move between columns.
