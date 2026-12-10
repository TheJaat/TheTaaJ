# desktop-10: window shadows (K231)

*Journal entry #NNN · MaK-WSL/desktop (Track F, 2026-12-10): the next of K231's looks, left open by desktop-4. Stacked on `hardfloat-1`. Boot tests: for the night (the user's rule since 2026-12-04: develop in the day, test at night).*

## What was missing

Windows were flat: frames drawn straight onto the desktop and onto each other. With two windows overlapping, only the one-pixel border said which lay on top. desktop-4 left shadows for later because of the damage: every change to a frame must also redraw the strip of screen its shadow covers, or a moved window leaves its shadow behind.

## What changed

- **`gui/src/desktop.rs`** - how big a shadow is, and the damage for it:
  - `SHADOW` (8 px) is how far a shadow reaches past the frame, right and down.
  - `with_shadow(frame)` and `Window::outer()` give the frame with its shadow.
  - Every place that damaged a window's frame now damages `outer()`: opening, closing, moving and dragging (old and new place), minimising and bringing back, maximising, snapping, raising on a click, and the focus going to the window on top.
  - The shadow is not part of the frame. Hit tests, cascading, snapping and maximising still go by frames.
- **`user/src/bin/display.rs`** - the drawing:
  - `draw_shadow` mixes the pixels right of and below the frame towards black, at most 96 of 255.
  - The amount falls with the square of the distance from a core, the frame moved 3 px right and down: light from above left, as the title bar and buttons already assume. So there is no square root and no blur pass.
  - It draws only two 8-pixel bands per window, clipped to the damaged rectangle.
  - `compose` draws each window's shadow just before its frame, bottom to top, so it falls on the windows below and the window lies on its own. There is none in high contrast.
  - **The composing shortcut** (copy only the top window's content when it covers the damaged area) finds the top window by `outer()`. So a window whose shadow alone reaches the area makes the whole area be composed, with the shadow, and a lower window's content is never copied over it.
- **`user/src/bin/play.rs`:** an unused import (`Format`, left by desktop-5) removed; the build warned about it.

`draw_shadow` is the display's own, not the toolkit's. Programs draw no frames, so no program draws a shadow, and the toolkit's locked interface (`gui/toolkit.lock`, toolkit 1.1) stays as it is. The first try put it in the toolkit: `toolkit_api`'s lock test refused it, which is the test working.

## Bugs

None found in the code changed. The four host tests that expected a frame's bare rectangle in the damage now expect frame and shadow; that is the change, not a bug.

## Limits

- **One shadow for every window, focused or not.** Many desktops give the focused window a deeper one. That is one more constant once someone wants it.
- **No shadow for the menu, the notifications or the task bar.** They are drawn over everything, and their own edges already set them apart.
- **The light theme's shadow is the same black at the same strength.** On a pale desktop it reads darker. Measured by eye only: there are no boots today.
- **A maximised window's shadow** falls off the screen, so nothing is drawn.

## Testing note

- **Host:**
  - `cd gui && cargo test`: 151 + 4 passed, including the updated damage tests: opening damages `outer()` (100, 50, 210 x 132 for a 200 x 100 window); a drag damages the old and the new place with their shadows; a click damages the raised window's `outer()`; closing damages the closed one's frame and shadow.
  - `make user64 user-aarch64`: built, no warnings.
  - `make unsafe-check`: passed.
- **For the night:**
  - `gui64-test`, `aarch64-gui-test` and the other tests that take a picture of the screen: `screen-test`, `deskbench-test`, `edit-test`, `languages-test`.
  - **`gui-test`'s two desktop pixels**, checked by exact colour (320,228 "where counter was" and 100,90 "where the terminal was"), are now guarded rather than left to chance (TheKernel `f5ae4d9`).
    - **Why they are clear:** a shadow falls only right of and below its frame. At the picture the only window is the terminal, last moved to (519, 330), so both points lie left of every frame and shadow.
    - **The guard:** before the colours are checked, the test reads the log up to the display's crash and requires that every other window has closed, and that the terminal's last place keeps both points left of or above it. Otherwise it fails saying so, not with a colour that is wrong for another reason.
    - **Proof:** the guard passes on two earlier `gui64` logs (TheTaaJ-night, TheTaaJ-sched). It refuses each log changed in one way: with window 5 never closed, and with the terminal moved to (90, 80).
  - The pointer check is safe: the arrow is drawn last, in exact colours, and shadows only darken, so they make no stray white.
