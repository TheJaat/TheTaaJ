# A light theme, snapping, virtual desktops (desktop-4, K231 and K233's first steps)

*Journal entry #NNN · MaK-WSL/desktop (Track F of the night of 2026-12-09, the user's "finish all the work overnight"): the first steps of K231 (the looks) and K233 (working with windows). Stacked on `desktop-3` and `gpu-2`, `main` merged in.*

## What was missing

- **One look:** the dark theme, or high contrast (K127). No light theme, and no way for programs to follow one.
- **Windows moved only by hand:** no snapping to halves or quarters, as every desktop has had for fifteen years; maximised only by its box or Alt+F10.
- **One desktop:** every window on the same screen.

## What was done

### K231: the light theme, switched while running

- **`Theme::light`** (`gui::toolkit`): dark text on pale panels, the amber title bar kept, so the window with the keys still looks like it belongs to the band.
- **`Theme::chosen(format, contrast, light)`** and **`Looks`**: high contrast wins over light and dark (it is for those who need it), and a program keeps both choices, so turning high contrast off goes back to light or dark, whichever was chosen.
- **A readability test for every theme** (`every_theme_s_text_is_readable`): WCAG's contrast ratio, at least 4.5:1 (AA), for text on panels, button text, and the title on the focused and unfocused bars. Light: 13.6:1 for text, 13.7:1 for buttons.
- **`Event::Light(bool)`** (window protocol kind 17, `idl/window.idl`), sent as `Contrast` is: to every window when it changes, and to a new window after `Opened` while it is on. `taaj::app` (every toolkit program), `counter` and `edit` follow it. A program that does not know it stays dark.
- **`abi::display::THEME` (21)**, one byte, 0 dark, 1 light (`idl/display.idl` `Theme 21`): the display's frames, panel, menu and a pale desktop gradient; every window told. A window may ask for it as for the other settings (`Request::Setting`, the settings window's path). Kinds 19 and 20 are desktop-3's `CRASH` and power-1's `BLANK` (the mailbox, MaK-WSL 10).

### K233: snapping and virtual desktops

- **Snapping** (`gui::desktop`, decided by the window manager): a title-bar drag let go with the pointer within `SNAP_EDGE` (8) pixels of the screen's left or right edge fills that half below the panel; in the edge's top or bottom quarter, that quarter. Let go in the panel itself (above its foot, where no title bar can go), the window is maximised. The place and size before are kept as a maximised window's are: its maximise box puts it back. A pointer reported off the screen is not a user's at an edge (a test drags to (5000, 5000)).
- **Four virtual desktops** (`DESKS`): each window is on one (`Window::desk`), and those on others are `away` - not drawn, not under the pointer, not on the task bar, not in Alt+Tab's round. A new window opens on the current one.
  - **Ctrl+Alt+Left/Right** switch, round; **with Shift**, the window with the focus is carried along and keeps the focus.
  - The keys go to the window manager (`Shortcut::Desk`, `CarryToDesk`), which decides (`Decision::Desk`, `SendToDesk`); the display's copy follows, as for every decision.
  - **A desktop with no window:** the focus goes to none, and the program that had it is told it lost the keys (`Response::blurred`, `Event::Focus(false)`).
  - **A restarted window manager** finds each window on its desktop and the current desktop shown: `Report::Existing` and `Report::Reset` carry them.
  - The display says "desktop 2" through the screen reader (K127).

## Bugs

1. **The dark theme's unfocused title was under WCAG's 4.5:1.**
   - **Evidence:** the new readability test failed: `dark: title on unfocused bar is 4.37:1, under 4.5:1` - the title text `#103018` on the unfocused bar `#708098`.
   - **Cause:** the colour was chosen by eye (K40).
   - **Fix:** the unfocused bar a shade lighter, `#7888A0`: 4.88:1. No screen test checks that colour's pixels.
   - **Proof:** the test passes for all three themes.
2. **Two window-manager protocol tests broke** when `Reset` grew a byte and kind 12 of `Shortcut` got a meaning: their "not a message" examples had become messages. The examples changed to ones that are still not messages (a byte over; kind 99).

## What is left (K231, K233)

- **The terminal** follows the light theme when Track B (`gui/src/terminal.rs`, tonight's) takes `Event::Light`; until then it stays dark on a light desktop.
- **The shell's `display theme light|dark`** and **a button in the settings window**: `shell.rs` and `settings.rs` are Track B's and Track D's tonight. Asked in the mailbox. Until then the display takes `THEME` from any window's `Request::Setting`.
- **Shadows, transparency, animations, smoother text, a wallpaper** (K231): shadows need each frame's damage to grow by the shadow (every `frame()` the damage uses); a wallpaper needs the display to read a file (it has no file system handle today: a grant).
- **Drag and drop** (K233): a protocol of its own (a drag started by the program on the user's own press, its text offered to the window it is let go over, as a paste), with fileman's side. Not tonight.
- **A search launcher** (K233).
- **Snapping by keys** (Super+arrows): TheTaaJ's keyboards have no Super key in the display yet.
- **A kept window's desktop across a display restart** (desktop-3's hold): it comes back on the current desktop.

## Testing note

- `cd gui && cargo test` (140): `every_theme_s_text_is_readable`, `high_contrast_wins_over_light_and_dark`, `a_window_let_go_at_an_edge_snaps_there`, `a_window_let_go_in_the_panel_is_maximised`, `virtual_desktops_show_only_their_own_windows`, `desks_are_switched_and_windows_carried_there`, and the protocol's round trips with `Light`, `Desk`, `CarryToDesk`, `SendToDesk`.
- `make idl-check`.
- Boots, on the whole stack (gpu-2, desktop-4, desktop-5), under the lock, KVM, on MaK-WSL, 2026-12-09: `deskbench64-test`, `gui64-test`, `screen64-test`, `edit64-test`, `boot64-test`, `aarch64-gui-test`, `aarch64-test` passed (the ones `touched-parts.py` picks for the display, gui and the wm protocol).
