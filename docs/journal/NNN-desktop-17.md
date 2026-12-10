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

## The blend's cost (the coordinator's question)

Measured on the host (i7-13620H, under WSL2), with a small program outside the repository (`~/scratch-taaj/trackF/blendbench`) using this branch's `gfx`: a 1920 x 1080 window mixed at 247 over another of the same size, 20 times, the median and the best. The host was busy with three kernel64-test sweeps (load 17 to 19), so the times wander; each was run three times or more.

| What | Median (ms) | Best (ms) |
|---|---|---|
| A solid window copied (`Surface::copy`) | 0.43 to 1.9 | 0.41 to 1.5 |
| `blend` with `Format::mix`, three divisions a pixel (the first version) | 5.3 to 8.2 | 5.3 to 7.5 |
| `blend` now (`mix_bytes`, two channels in one multiplication) | 2.5 to 4.3 | 2.5 to 4.1 |
| The same loop, bare (no rows, no checks) | 1.8 to 3.0 | 1.7 to 2.2 |
| 8 pixels at a time in 16-bit lanes, for the compiler to vectorise (SSE2's `pmullw`) | 2.8 to 3.6 | 2.7 to 2.8 |
| The first version built for AVX2 (`x86-64-v3`) | 2.4 | 1.8 |

- **What was done:** `blend` now mixes formats whose channels are whole bytes (`Format::bytes`: XRGB8888 and its BGR twin) with `mix_bytes`, the bytes at 0 and 16 in one multiplication and the one at 8 in another. Division by 255 becomes (t + (t >> 8)) >> 8 with t = x + 128. That is exact for every value up to 255 x 255, so the pixels are the same as `mix`'s: `mixing_bytes_two_at_a_time_is_mix_for_every_value` checks every channel value under and over at every alpha (in release; a sample in debug). Other formats still use `mix`.
- **SIMD:** the 16-bit lanes the compiler vectorises for SSE2 were no faster than the two-at-a-time scalar loop. AVX2 helped the first version, but TheTaaJ's programs are built for the baseline x86-64: the kernel does not turn on XSAVE, so AVX faults (#UD). Hand-written SSE2 (and NEON for AArch64) could be the next step if a translucent window ever shows in a profile.
- **Only the damaged area** was already what is mixed (above, in Limits).

## Limits

- **The user can't choose a window's opacity yet:** only its program can. A key or a menu for it is the next step (a window-manager shortcut, or the settings' window, which is another lane's).
- **One opacity for the whole content,** not per pixel: a window's pixels have no alpha today, and every program would have to fill it. Rounded corners or a see-through part of a window need that.
- **The cost** (measured, see below): a full 1920 x 1080 translucent window costs about 2.5 to 4 ms to draw, against 0.4 to 1 ms for a solid one copied. Only the damaged rectangle is mixed, never the whole window: `compose` draws into the region of the damage, and `blend` is cut to it. search's 560 x 380 window is a tenth of a full screen.
- **No blur** behind the content, as some desktops do: it would read many pixels for each one drawn.

## Testing note

- **Host:**
  - `cd gfx && cargo test`: 19 passed, with `mixing_bytes_two_at_a_time_is_mix_for_every_value` (and `cargo test --release mixing`: every value) and `a_blend_mixes_by_alpha_and_cuts_as_a_copy_does` (half over black is 0x80 each; 0 leaves it, 255 copies; off every edge only what lands is mixed, nothing panics).
  - `cd gui && cargo test`: 174 + 4 passed, with `opacity_comes_in_steps_and_never_below_the_least` (every value of 0 to 255) and `a_kept_window_reads_back_as_it_was` (the opacity in byte 13's top bits, the desk and minimised kept beside it; the same step changes nothing).
  - `cd protocols && cargo test`: 41 passed; `window_requests_are_gui_s` has two Opacity cases.
  - `make idl` and `make idl-check`, `make user64`, `make unsafe-check` (x86_64 and AArch64 programs): passed.
  - `tools/lanes-check.py` passed; `tools/ready-check.py` gave only "want exactly one journal", as every stacked branch does.
- **For a night test:** gui-test could open `search` over `view`'s wallpaper and take a screendump: the search window's content pixels should differ from a solid draw by the picture behind (a few per cent of each channel at 247). Not added tonight (development only).
