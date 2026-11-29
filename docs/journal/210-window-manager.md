# The window manager, a program of its own

*Journal entry #210 · a step, MaK-WSL/desktop's K?-window-manager (written on MaK-WSL, 2026-11-29). The window server, `display`, drew the windows and also decided everything about them: which window a press raises and focuses, where a dragged one goes, which close box was clicked, whose content a press is for, where a new window opens. Now those decisions are `wm`'s, a program of its own; `display` draws what it decides. A crash in the window manager costs the pointer for a moment - the screen, the windows and the keys stay - and a new manager finds the windows where they were.*

## Why

K115 (entry 175) took the terminal out of the window server, so that a bug in it costs one window, not the screen. The window manager is the next piece: it is policy - resizing, minimising, a task bar (K40), a panel (K119) - and policy is where most of the desktop's changes will come, so it should be where a mistake costs least. And one window manager can then be swapped for another without touching the drawing.

## How it works

- **The cut**: `gui::desktop::Desktop` already made every decision as pure logic (entry 151). Now there are two of them. The manager's decides: `display` sends it what the pointer does, and it answers with decisions. The server's is a copy, which it draws: each decision is carried out on it through the same `Response` as before (damage, focus, a delivery, a close), so `display`'s log lines and drawing are what they were. New on `Desktop`: `open_as` (a window under the server's number), `place`, `bring_to_top`, `focus_on`.
- **`gui::wm`**: the protocol and the manager's mind, tested on the host. The server's `Report`s: `Reset` (no windows, a screen this big), `Opened`, `Existing` (bug 1), `Closed`, `Focused`, `Pointer`, `Crash` (a test). The manager's `Decision`s: `Hello`, `Place`, `Raise`, `Focus`, `Deliver`, `Close`, `Moved`. `Manager::report` turns a report into decisions: a new window placed (the cascade, or where the terminal goes) and focused; a pointer report into raise, place, focus, deliver, moved, close - found by comparing the stack before and after `Desktop::pointer`.
- **`wm`**: that, and two channels. It says hello when it starts; it is started by init where there is a display, restarted when it ends, stopped before the display at shutdown, and among the interactive services (priority -5).
- **`display`**: sends `Pointer` for every report of the mouse (the arrow it still draws at once), `Opened` and `Closed` for every window, and `Reset` when it starts. Reports the manager has no room for are held in order (`Held<64, 32>`), so a press or a release is not lost among the moves. Its main loop waits on the decisions too. To a manager that says hello it tells the screen as it is: `Reset`, every window bottom first where it is (`Existing`), and the focus. A new window is still shown at once, on top with the focus, where the manager will put it; the manager's word is applied when it comes (the same place: both run the same `Desktop`).
- **init**: four new grants (62-65), the two channels' ends; init keeps them all, so a new manager or a new display takes over the same queues.
- **The test** (`gui64-test`, `aarch64-gui-test`): every click, drag, raise and close box of the window test is now the manager's. And a new step, `display crash wm` (abi::display::CRASH_WM, through the terminal and the display): the manager panics, init starts it again, the display tells it the 2 windows, the focus stays on the terminal, and the drag of the terminal and counter's close box that follow are the new manager's - and land where they did before.

## Bugs

**1. A new manager moved the focus.** The first run passed, but its log showed `focus: window 2 "counter"` right after the new manager was told the windows, while the terminal had the focus: the server told it each window with `Opened`, and the manager answered each as a new window - placed (where it was: nothing moved) and focused - so the focus went to each in turn, ending on the top one. The next click hid it. Now the windows already there come as `Existing`: taken as they are, nothing decided. The test now fails if the focus moves between the hello and the drag.

## How I checked it

- **Host**: `gui` (the protocol both ways, refused messages; a new window placed and focused, a press raising and focusing, a drag placing and ending, a press on content delivered, a close box asking, a closed window passing the focus on, a new manager told the screen and deciding nothing, a reset; `Desktop::open_as`, `place`, `bring_to_top`, `focus_on`).
- `gui64-test`, `aarch64-gui-test`: passed, with bug 1 in the log; with it fixed, passed - the focus stays on the terminal across the manager's restart.
- `make test64`: passed whole, every part (56 min).

## What is still missing

- **The boot console**: the item also named "the boot console as a program of its own". What that is to cover was never written down: it stays open, as K?-boot-console, to be agreed first.
- **The desktop benchmark** (`display bench`, K114) still drags the terminal through the server's own `Desktop`: it measures drawing, not the round trip to the manager. A mouse's drag now crosses two processes for every move.
- **A manager that hangs** (as opposed to one that crashes) is not noticed: it is watched by its ending only, as the terminal is. The pointer would stop moving windows; the keys and the screen go on.
- The manager decides nothing the server did not decide before: resizing, minimising and a task bar are K40's, now in `wm`.

## Testing note

```
make gui64-test
```

| Look for | You should see |
|---|---|
| `build/gui64.log` | `[wm] window manager ready`, `[display] a window manager said hello: told it 0 windows` at the start |
| | after `display crash wm`: `[wm] asked to crash`, `[init] wm ended with code -2 - restarting it`, `[display] a window manager said hello: told it 2 windows` |
| | then `[display] window 1 moved to (519, 330)` - the new manager's drag |

By hand, in `make run64`: `counter &`, drag it about; `display crash wm` - the windows stay, and a second later they can be dragged again.

Automated: `make gui64-test`, `make aarch64-gui-test`, `make test64`
