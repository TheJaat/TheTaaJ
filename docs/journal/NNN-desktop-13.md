# desktop-13: a wallpaper (K231)

*Journal entry #NNN · MaK-WSL/desktop (Track F, 2026-12-10): K231's wallpaper. Stacked on `search-1`. Boot tests: for the night (the user's rule since 2026-12-04: develop in the day, test at night).*

## What was missing

K231 (the looks) left a wallpaper for later (desktop-4's journal). The desk showed only the theme's gradient. The obvious way, the display reading a picture file, is the wrong one: the display must never wait on the disk while it draws, and it has no file service channel.

## What changed

- **Window request 13, `Wallpaper { width: u32, height: u32 }`, with a memory handle** (`idl/window.idl`, `idl/abi.lock`, `gui::protocol`; the generated `protocols` crate, its C header and `docs/protocols/window.md` by `make idl`). The pixels are in the screen's format, as a window's are. Both sides are 1 to SIZE_MAX, or both 0, which means no wallpaper. Announced in the mailbox (76): the next free window request is 14.
- **`Window::wallpaper(Some((width, height, pixels)) | None)`** (`user/src/window.rs`):
  - The pixels go into a new memory object, which is then **sealed** (J58), so they can't change under the display. The display gets a read-only copy of the handle.
  - The program may end afterwards: the object lives while the display holds it.
- **The display** (`user/src/bin/display.rs`):
  - **It maps the object read-only and draws from it in place,** so no copy is kept in its own memory. It checks the object holds width x height pixels before using it. A new wallpaper drops the old one: `Wall`'s drop unmaps and closes it. A picture that can't be used leaves the old one, and is logged.
  - **`Backdrop::draw`** shows the picture from the panel's band down. Each picture column is worked out once per drawn area, not once per pixel.
  - **High contrast wins:** the plain black desk stays.
  - **Its log lines:** `[display] wallpaper WxH, from window N`, `[display] wallpaper: none, from window N`, and the refusals.
  - **Its width:** `Backdrop` now keeps the desk's width, and a change of monitors (MONITORS) updates it.
- **`gui::wallpaper`** (new, host-tested):
  - `cover(picture, desk)`: the middle of the picture with the desk's proportions. A wider picture loses its sides, a taller one its top and foot.
  - `source(at, length, shown)`: the nearest picture pixel for a desk pixel, never past the shown part.
- **`view`'s `w` key:** the picture it shows becomes the wallpaper, first made no bigger than 1920 x 1200 (`WALL_MOST`). A 24-megapixel photo then costs a 9 MB object, not 96 MB. Transparent parts go over black.
- **Taking it away:** `view`'s `W`, or `search`'s "wallpaper none" (found among the settings), sends `wallpaper(None)`, and the gradient comes back.

## Bugs

None found. The code was written while builds were held for the sweeps' memory, and then built and host-tested at the first try (see the Testing note).

## Limits

- **Not kept across a display restart.** The hold (K204) keeps windows, not the wallpaper. A display started again shows the gradient until a program gives the picture again.
- **Not kept across a boot.** There is no setting saved on the disk yet for it. That would be the settings' store, another lane's.
- **One picture over all monitors.** With two monitors it covers the whole desk, across both. A picture per monitor would need the request to name one.
- **Nearest pixel, not smoothed, when the desk is bigger than the picture.** A picture smaller than the screen looks blocky; `view` sends up to 1920 x 1200, so on today's screens it is made smaller (with `fitted`'s averaging), not bigger.
- **Any window may set it.** It can't cover a window, the band or the system's screens, so it can't pose as them. A per-program right would come with K125's channel per program.

## Testing note

- **Host:**
  - `cd gui && cargo test`: 167 + 4 passed, including `gui::wallpaper`'s 4 tests (the same proportions show all of it; a wider picture loses its sides and a taller one its top and foot; nothing to show; each desk pixel reads inside what is shown), and the protocol's round trips with `Wallpaper` (1920 x 1080, and 0 x 0), with one side 0 or past SIZE_MAX refused both ways.
  - `make idl` (the generated `protocols/src/window.rs`, `window.h` and `docs/protocols/window.md`), `make idl-check`: passed.
  - `cd protocols && cargo test`: 41 passed, `window_requests_are_gui_s` with its 18 cases among them.
  - `make user64` and `make unsafe-check` (which builds the AArch64 programs too): passed. The display's new `unsafe` read has its SAFETY comment.
  - `tools/lanes-check.py` passed; `tools/ready-check.py` gave only "want exactly one journal", as every stacked branch does.
- **For the night:** gui-test's very last step, x86_64 only (the picture, `/www/look/tile.png`, is the web site's, which only that disk has):
  - Alt+Tab to the terminal (by number, round from calc), `view /www/look/tile.png`, then `w`, then `W` (view's key that takes the wallpaper away, added for this: `search` is not on the test disk).
  - Two screendumps of each state, since the frame may follow its log line. The best pair counts.
  - **Required:** `[display] wallpaper 64x32, from window N` and `[display] wallpaper: none, from window N`; at least 100000 desk pixels below the band changed by the wallpaper; at most 30000 still changed after it is taken away (a window drawn late changes at most view's 200x120).
  - The waits are for lines only this step makes (view runs nowhere before it). Once `focus-check-1` is merged they become `next:`.
  - The check itself was tried on the host on made-up 1024x768 pictures: a wallpaper drawn and then taken away passes; one never drawn, and one never taken away, each fail.
