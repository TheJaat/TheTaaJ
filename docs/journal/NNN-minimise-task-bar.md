# Minimise, and a task bar

*Journal entry #NNN · a step, MaK-WSL/desktop's K40, its first part (written on MaK-WSL, 2026-11-29). K40 is "resize, minimise, a task bar". This step does the two that are the window manager's alone: a minimise box in every title bar, and a task bar in the band at the top of the screen, a button for every window. Resizing needs every program to draw at a new size, and is K40's next step.*

## Why

With more than one terminal (entry 207) and programs' windows beside them, the screen fills; a window could only be dragged aside or closed. Now one can be put away and brought back. The task bar also says what is open, and which window has the keys.

## How it works

- **`gui::desktop`** (pure logic, tested on the host):
  - A window may be **minimised**: not drawn, not under the pointer (`part` says none), and the focus, if it had it, goes to the top window left (`top_shown`). The last window put away keeps the focus: there is nothing else to give it to.
  - **The minimise box**: a square like the close box, left of it - or where the close box would be, on a window with none (the terminal). A press on it puts the window away.
  - **The task bar**: in the band (`gui::terminal::band_end`), from three tenths across to the right edge, a quarter of the band down and half of it high. A button for every window, in the order they opened, at most 180 wide, sharing the bar if there are many. A press on a button: a minimised window comes back (on top, with the focus); the window on top with the focus is put away; any other is raised and focused. The windows cover the task bar, as they cover the band.
  - The task bar is drawn again whenever what it shows changes: a window opened, closed, focused, put away, brought back, its title changed.
  - `Response` says `minimised` and `restored`, as it says `close`.
- **`gui::wm`**: two new decisions, `Minimise` and `Restore`, found in the `Response` of the manager's `Desktop::pointer`; and `Existing` says whether the window is minimised, so a manager started again knows.
- **`display`**: carries out `Minimise` and `Restore` on its copy (`[display] window N minimised`, `... restored`); draws no minimised window; draws the task bar after the backdrop, before the windows (`toolkit::draw_task`: the focused window's button navy with amber text, the others grey, a minimised one only outlined); and the minimise box in each title bar (`toolkit::draw_frame`: a bar at its foot), the title cut before it.
- **The test** (`gui64-test`, `aarch64-gui-test`): after the terminal's drag - so by the window manager started again by the test before it - counter's minimise box at (412, 162) puts it away; its task bar button at (585, 32) brings it back, with the focus, and its close box then closes it as before. The screen's picture: the terminal's button navy, as it has the focus, and the band where counter's button was.

## Bugs

**1. `gui` fell below its coverage floor.** The first `make test64` failed `coverage`: `gui` at 94.4% of its lines, its floor 95 (J96) - the new drawing (`draw_task`, the minimise box in `draw_frame`) had no host test. Now it has: the minimise box's place and mark; a task button focused, not, put away, moved, its title cut. `gui` is at 96.0%.

Otherwise the first runs of both GUI tests passed. Two of `gui::desktop`'s own tests changed, as they should: closing a window now draws the task bar again too, and the terminal's title bar has a minimise box at its right end, where it has no close box.

## How I checked it

- **Host**: `gui` (the minimise box and the task buttons drawn; the task bar's place and its buttons in order, many windows sharing it; the minimise box's place, a press on it putting a window away and the focus moving, the window no longer under the pointer; a task button bringing it back, raising and focusing another, putting away the one on top; the last window keeping the focus; a closed window's focus going to the top window shown; the decisions `Minimise` and `Restore`; `Existing` with a minimised window).
- `gui64-test`, `aarch64-gui-test`: passed, and the screen's picture shows the task bar.
- `make test64`: passed but `coverage` (bug 1) and `tcp64-test` - the kernel's own self-test there, `[fscheck] FAILED: a silent service: gave up after over a second`, then a panic, before the network was reached: a timing check under the run's load, nothing of the desktop's. With bug 1 fixed, `make test64-again`: both passed.

## What is still missing

- **Resize**: K40's next step - a handle in `wm`, and every program drawing at a new size.
- **The keyboard**: no shortcut to put away or bring back (Alt+Tab, say); the task bar is the pointer's.
- **The last window put away keeps the focus**: keys typed then go to a window that is not shown.
- **A panel** (K119): the task bar is the start of one - a clock, a menu to start programs, are its.

## Testing note

```
make gui64-test
```

| Look for | You should see |
|---|---|
| `build/gui64.log` | `[display] window 2 minimised`, then `[display] window 2 restored` |
| `build/gui64.log.ppm` | the band with a button for the terminal, navy |

By hand, in `make run64`: `counter &`; click the `_` box in its title bar - it goes, and its button in the band is outlined; click the button - it comes back. Click the terminal's button while the terminal is in front - it is put away.

Automated: `make gui64-test`, `make aarch64-gui-test`, `make test64`
