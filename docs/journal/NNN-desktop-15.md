# desktop-15: the Super key, and snapping by keys (K233)

*Journal entry #NNN · MaK-WSL/desktop (Track F, the night of 2026-12-10: development only). K233's last piece. Stacked on `desktop-14`. Boot tests: for a night test.*

## What was missing

K233's snapping came with desktop-4, but only by dragging a window to an edge. Its journal left "snapping by keys (Super+arrows): TheTaaJ's keyboards have no Super key in the display yet". Every branch and the mailbox were searched first: none had a Super key.
- USB keyboards gave Super as 125 and 126 already (`input::usb`'s modifiers).
- The PS/2 decoder, which QEMU's and most PCs' keyboards go through, dropped E0 5B and E0 5C as unknown, so the display never saw Super.

## What changed

- **`input`:**
  - `evdev::from_scancode` reads E0 5B, E0 5C and E0 5D (the menu key) as 125, 126 and 127, and `evdev::scancode` gives them back for virtio keyboards.
  - The decoder makes them `Key::Unknown(code)`, so `terminal_bytes` sends a terminal nothing for them, while `Decoder::code` says 125 to 127 and the display gets the key.
  - Tests: the three in the round trip, and the codes after a press and a release.
- **`gui::desktop`:**
  - `Snap::Full`: all the room below the panel, the same place and size as maximising.
  - `Snap::index` and `from_index`, for the window manager's channel.
- **`gui::wm`:**
  - `Shortcut::Snap(Snap)` (kind 14, the snap's number) snaps the window with the focus, as a drag's snap does: `Place`, then `Resize`.
  - `Shortcut::Unsnap` (kind 15): a snapped or maximised window goes back to where and how big it was before (`maximise`'s toggle). Any other window is put away (`Minimise`).
  - Neither does anything while a window is moved or resized by keys.
  - Tested: `super_and_the_arrows_snap_maximise_and_put_back` (left half, the full room, back to the first place and size, then put away, nothing while moving by keys), the round trips, and refusals of a seventh snap and of an Unsnap with a number.
- **`gui::protocol`:** `SUPER` (8) joins SHIFT, CONTROL and ALT in `Event::KeyCode`'s modifiers. The IDL's comment says so, and `make idl` wrote the protocols out again.
- **The display:**
  - Either Super key sets `SUPER`.
  - **Super with Left, Right, Up or Down**, without Ctrl or Alt, goes to the window manager as `Snap(Left)`, `Snap(Right)`, `Snap(Full)` or `Unsnap`, and never reaches a window. Logged as `[display] Super+Left`, and so on.
  - **Super pressed and let go with nothing between** opens the panel's menu, as Ctrl+Escape does. Logged as `[display] Super alone: the menu`. It doesn't do this while the system's own screen is up.

## Bugs

1. **The first draft kept Super's release from the window.** When Super alone opened the menu, the release returned early, so the window that had heard Super's press never heard its release and would think Super still held.
   - **Cause:** a `return` after telling the window manager.
   - **Fix:** the release goes on to the window as every key's does. Only the menu is added.
   - **Proof:** by reading. The display builds.

## Limits

- **No quarters by key.** Super+Left then Up (a corner) isn't done: one arrow, one place. The quarters are a drag's (desktop-4).
- **Super+Up on a maximised window** snaps it again to the same place. Super+Down puts it back.
- **The menu key (127)** is read but does nothing yet. A window's context menu is the program's.
- **Boots for a night test:** QEMU's `sendkey` names Super `meta_l`. A gui-test step (`meta_l-left`, then `[display] Super+Left` and the focused window's `moved to (0, 48)`) is the natural one. It isn't added tonight: the user's rule for tonight is development only, and the window-number checks after it would need a look.

## Testing note

- **Host:**
  - `cd input && cargo test`: 93 passed.
  - `cd gui && cargo test`: 171 + 4 passed.
  - `make idl`, `make idl-check`: passed.
  - `make unsafe-check`, which builds the x86_64 and AArch64 programs: passed.
  - `tools/lanes-check.py` passed; `tools/ready-check.py` gave only "want exactly one journal", as every stacked branch does.
- **For a night test:** the step in Limits.
