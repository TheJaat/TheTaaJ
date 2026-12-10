# desktop-17: translucent windows (K231)

*Journal entry #NNN · MaK-WSL/desktop (Track F, the night of 2026-12-10: development only). Stacked on `desktop-16`. Boot tests: for a night test.*

Also in this branch: desktop-14's journal records that its bracketed-paste gap was closed by Track B's `term-16`.

## What was missing

K231 (the looks) asked for transparency. desktop-4 left it for later, and desktop-10 (shadows), desktop-13 (a wallpaper) and desktop-16 did not take it up. Every window was solid. Every branch was searched first (`git log --remotes=origin -S`/`-G` for opacity, translucent and alpha in the display and gui, and docs/items, the mailbox): only desktop-10's shadows mix anything over what is behind them.

## What changed

- **Window request 15, `Opacity(u8)`** (`idl/window.idl`, `idl/abi.lock`, `gui::protocol::Request::Opacity`, the generated `protocols/`, `docs/protocols/window.md`): 255 solid, as every window starts; less, what is behind shows through. One byte, and every value is a valid request. `taaj::window::Window::opacity` sends it.
- **Steps, and a floor** (`gui::desktop::opacity`): the display takes the nearest of 16 steps of 8 below 255, from 255 down to 135, and raises anything lower to 135.
  - **The floor is a safety rule:** a window the user can hardly see, laid over another program's, would take the clicks and keys meant for that one (clickjacking). At 135 of 255 a window is always plainly there.
  - **Steps** so that four bits hold it exactly: byte 13 of a kept window (`Kept`, `Window::kept`) has its top four bits free, beside minimised, motion and the desk. A display started again (K204) shows each window as it was. A display from before this wrote 0 there, which reads as solid.
- **`Desktop::set_opacity`** keeps it in the window (`Window::opacity`) and says whether it changed. The display then keeps the window again and draws its content again.
- **Drawing** (`gfx::Surface::blend`): while composing, bottom to top, a translucent window's content is mixed over what is drawn below it by then, each channel in the screen's own bits as `Format::mix` mixes. Not in linear light, as text-1's glyph edges are: what is mixed here is two whole pictures, where the plain average is what eyes and other compositors expect.
  - Everything under a damaged rectangle is drawn again from the desk up each time, so nothing is mixed twice. A window below that changes is seen through the one above it.
  - **Only the content:** the title bar and border stay solid, so whose window it is stays plain.
  - **High contrast wins:** every window is solid.
- **`search`** asks for 247, one step: a little of the desk shows behind it, its list still read over any picture.

## Bugs

1. **The composing shortcut would have hidden what is behind** (found while writing, before any build).
   - **Evidence:** `compose` copies only the top window's content when it covers the whole damaged rectangle - nothing else can show there. With a translucent top window, a damage inside it (the program drawing) would have copied its pixels solid, and the windows behind would vanish under it until something else was damaged.
   - **Cause:** the shortcut assumed every window is solid.
   - **Fix:** it is taken only when the top window is solid, or high contrast is on.
   - **Proof:** read in the code; a boot's screen check would show it (Testing note).

## Limits

- **The user can't choose a window's opacity yet:** only its program can. A key or a menu for it is the next step (a window-manager shortcut, or the settings' window, which is another lane's).
- **One opacity for the whole content,** not per pixel: a window's pixels have no alpha today, and every program would have to fill it. Rounded corners or a see-through part of a window need that.
- **The cost:** a translucent window's damage mixes each pixel (three channel divisions) where a solid one is copied: 213 000 pixels for search's 560 x 380 window each time it is drawn. Not measured yet.
- **No blur** behind the content, as some desktops do: it would read many pixels for each one drawn.

## Testing note

- **Host:**
  - `cd gfx && cargo test`: 18 passed, with `a_blend_mixes_by_alpha_and_cuts_as_a_copy_does` (half over black is 0x80 each; 0 leaves it, 255 copies; off every edge only what lands is mixed, nothing panics).
  - `cd gui && cargo test`: 174 + 4 passed, with `opacity_comes_in_steps_and_never_below_the_least` (every value of 0 to 255) and `a_kept_window_reads_back_as_it_was` (the opacity in byte 13's top bits, the desk and minimised kept beside it; the same step changes nothing).
  - `cd protocols && cargo test`: 41 passed; `window_requests_are_gui_s` has two Opacity cases.
  - `make idl` and `make idl-check`, `make user64`, `make unsafe-check` (x86_64 and AArch64 programs): passed.
  - `tools/lanes-check.py` passed; `tools/ready-check.py` gave only "want exactly one journal", as every stacked branch does.
- **For a night test:** gui-test could open `search` over `view`'s wallpaper and take a screendump: the search window's content pixels should differ from a solid draw by the picture behind (a few per cent of each channel at 247). Not added tonight (development only).
