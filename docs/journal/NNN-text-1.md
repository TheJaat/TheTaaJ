# text-1: small TrueType text drawn better (K231)

K231's text quality step: TrueType glyphs at 9 to 14 pixels per em, where the desktop's small text is, drawn as the systems people compare with draw theirs. There are three changes:
- the glyph is hinted (light hinting);
- it is darkened at small sizes;
- its edges are blended in linear light.

Subpixel (LCD) rendering is there for whoever asks for it, and off by default. All of it is measured against FreeType's drawing of the same line, and the rasteriser's cost is measured before and after.

## What changed

- **`ttf`:**
  - **`rasterise_with(font, glyph, size, Render)`:**
    - **`Render`:** `hinting`, `darken`, `subpixel`.
    - **`Render::DEFAULT`:** hinted and darkened, no subpixels: what the desktop draws with.
    - **`rasterise`:** still draws the outline as it is (`Render::PLAIN`), byte for byte as before. Its 16 tests did not change.
  - **Light hinting, only up and down,** the way FreeType's autohinter does it in its light mode (`af_latin_metrics_scale_dim`):
    - **The fit:** the small letters' height with the round ones' overshoot (the top of 'o') is fitted to whole pixels, rounded up from three eighths of a pixel (FreeType's `(v + 40) & ~63`). The glyph is scaled by as much.
    - **The flat tops:** the x-height and the capitals' height are each rounded to a pixel's edge at that scale.
    - **The heights between them** are stretched to fit, piecewise.
    - **Blue zones:** a flat edge within a quarter of a pixel of the baseline, the x-height or the capitals' height is taken to be on it, as the autohinter's blue zones take it.
    - **What it keeps:** widths and shapes are untouched.
    - **Font metrics:** `Font` gains `x_height`, `x_overshoot` and `cap_height`, read from the outlines of 'x', 'o' and 'H' when the font is parsed.
  - **Stem darkening:**
    - **What:** the outline is made wider sideways (`FT_Outline_EmboldenXY` with no height, so what hinting put on pixels stays there), by `darkening(size)`: 0.3 px at 9 and below, falling to nothing at 18.
    - **Why:** blended in linear light, thin dark strokes on a light ground would otherwise fade - which is why FreeType and macOS darken.
  - **Subpixel:**
    - **What:** three coverages a pixel: the outline drawn three times as wide, then FreeType's default LCD filter (`[8, 77, 86, 77, 8]`/256) over the subpixels. `Glyph::subpixel` says which a glyph is.
    - **Default:** off, as it suits only screens with RGB stripes in that order.
  - **`sqrt` of its own:** ttf is `no_std`.
- **`gfx`:**
  - **`Format::mix_light`:** mixes in linear light, through sRGB's curve as tables (`gfx::srgb`, checked against the formula entry by entry). A pixel half covered by white on black is now sRGB 188 (half the light), not 128 (a quarter of it).
  - **`Format::mix_channels`:** an alpha a channel. A format whose channels are not 8 bits mixes as before.
  - **`Surface::coverage`:** blends this way.
  - **`Surface::coverage_rgb`:** new: subpixel glyphs.
- **`gui::glyphs`:**
  - **How glyphs are drawn:** they are rasterised with `Glyphs::render()`, `Render::DEFAULT` unless `set_render` says otherwise.
  - **Subpixel glyphs:** drawn with `coverage_rgb`, also when cut at a cell's edge.
  - **Who sees it:** every program that draws TrueType glyphs through `gui::glyphs` (the terminal, the toolkit's text beyond ASCII) gets the new drawing.
- **The reference images (`ttf/tests/text/`):**
  - **The line:** `line.h` holds it: Hamburgefonstiv, the figures, and capitals.
  - **The tool:** `ft-reference.c` draws the line with FreeType (Ubuntu 26.04's, 2.14), light hinting, in DejaVu Sans Mono at 9 to 14 px: `ft-SIZE.pgm`. The images are kept in the tree, so the test needs no FreeType; the tool is only for making them again.
  - **Ours:** `ours-SIZE.pgm` are TheTaaJ's own drawings as accepted.
- **The tests (`ttf/tests/text_quality.rs`):**
  - **Against FreeType:** hinting brings the line nearer FreeType's at every size from 9 to 14, by more than a fifth over the six, and less than 4/255 a pixel is left.
  - **The x-height:** a hinted 'z''s top is on the row FreeType puts it on at each size.
  - **Darkening:** darker below 18 px, never by as much as a bold, nothing from 18 up.
  - **Subpixel:** three coverages a pixel, coloured at the edges, the same ink as grey within a tenth.
  - **Regressions:** our drawing matches the accepted images exactly. `TEXT_REFERENCE=write` writes them again after a change that is meant.
- **`ttf/examples/raster_cost.rs`:** the cost of a glyph each way.

## Measurements

The line's mean difference from FreeType's light hinting, in 255ths a pixel, DejaVu Sans Mono (`cargo test --test text_quality -- --nocapture`):

| size | plain (before) | hinted |
|---|---|---|
| 9 | 3.18 | 2.20 |
| 10 | 7.94 | 2.34 |
| 11 | 2.30 | 2.11 |
| 12 | 4.36 | 2.55 |
| 13 | 4.82 | 2.29 |
| 14 | 4.07 | 2.79 |

At 10 px the plain x-height is 5.47 pixels: drawn plain, every small letter's top is a soft row. Hinted, it is 6, as FreeType draws it. The heights now match FreeType's at all six sizes (x-height 5, 6, 6, 7, 7, 8; capitals 7, 8, 8, 9, 9, 10). What is left is the autohinter's other moves - stems' edges, which this does not move.

The rasteriser's cost, a glyph, the best of five runs of 200 x 6 sizes x 94 glyphs, on MaK-WSL (`cargo run --release --example raster_cost`):

| way | ns a glyph |
|---|---|
| before text-1 (`rasterise`, the code before this branch) | 1336 |
| plain (`Render::PLAIN`, now) | 1343 |
| hinted | 1364 |
| hinted, darkened (the default) | 1655 (+23%) |
| and subpixel | 2447 (+83%) |

Laying a glyph on the screen, a 13 px glyph's coverage (8 x 13) a million times, the best of five (`cd gfx && cargo run --release --example blend_cost`):

| way | ns a glyph |
|---|---|
| `Format::mix` (before text-1) | 362 |
| `Surface::coverage`, `mix_light` (now) | 540 (+49%) |

- **The default costs a quarter more**, nearly all of it in the emboldening; hinting is nearly free.
- **The blending's half more is paid at every draw,** but only for glyphs drawn by TrueType. Printable ASCII is still the bitmap font, in the terminal (`draw_line`) and the toolkit (`Glyphs::wanted`), so a screen of ASCII costs what it did.
- **It is paid once per glyph:** glyphs are kept once drawn (`gui::glyphs`), so a screen of text costs it once a character and size.

## Bugs

1. **The first reference images were of nothing.**
   - **Evidence:** the first comparison with FreeType differed by 32/255 a pixel at every size, and hinting changed nothing.
   - **Cause:** the test and the tool used the DejaVu Sans that TheTaaJ carries. That is a subset with only what DejaVu Sans Mono has not (Hebrew, more Arabic) and no Latin letters. FreeType drew the missing glyph's box for each letter; TheTaaJ drew nothing.
   - **Fix:** the line is drawn in DejaVu Sans Mono, the font the desktop draws Latin with. The tool leaves out a character the font has not, as the test does.
   - **Proof:** the table above.
2. **Hinting at 10 and 14 px took the line further from FreeType's.**
   - **Evidence:** 10 px went from 7.94 to 13.56 with the x-height simply rounded, and 14 px from 4.07 to 5.83 with the x-height alone fitted.
   - **Cause:** two differences from FreeType's light mode.
     - **The rounding:** FreeType rounds the small letters up from three eighths of a pixel (5.47 is 6, not 5).
     - **The overshoot:** FreeType fits the round letters' overshoot, not the flat x-height, and then rounds the flat tops at the new scale. Measured with FreeType itself: `bitmap_top` of 'z', 'H' and 'o' at each size.
   - **Fix:** the same rule.
   - **Proof:** every size nearer; the heights equal FreeType's (`the_x_height_on_a_pixel`).
3. **A near-empty row above a hinted 'z'.**
   - **Evidence:** its top row was `[0, 3, 3, 3, 2]`.
   - **Cause:** DejaVu's 'z' is 2 units above its 'x'.
   - **Fix:** blue zones: a flat edge within a quarter of a pixel of a reference height is put on it. Edges on whole pixels, give or take a float's error, no longer make a row of nothing.
   - **Proof:** the top row is firm (`the_x_height_on_a_pixel`).

4. **boot64-test failed once: stale text after the last typed line (not this branch's).**
   - **Evidence:**
     - The first boot run on this branch said "the screen is not what the display painted": `check-screen.py` counted 4901 sampled pixels of text where a cleared screen has at most 700.
     - The serial log ends at `line 300 of 300` and cat's exit; qemu-boot said "the last line typed did not run".
     - The rerun on the same commits passed.
     - TheJat-WSL saw the same failure once on their `trim-1` (passed on rerun), a branch based on main that does not touch text drawing.
   - **Cause:** not text-1's. The test's last steps - the clear, and the one word after it - never reached the shell after the 300 lines, under load (other tracks' builds were running beside the lock's boots). The 300 lines and everything after them are printable ASCII, which the terminal draws with the bitmap font, not through the rasteriser or `Surface::coverage` (`draw_line`, `Glyphs::wanted`). Neither of this branch's costs (above) is on that path.
   - **Fix:** none here. It is a pre-existing timing issue in boot64's last typed steps under load, seen on main-based branches too, and reported to the coordinator.
   - **Proof:** the rerun passed (see Testing). The blending cost was measured to rule out a slowdown.

## Limits

- **No horizontal hinting, no stem snapping:** FreeType's light mode does not snap stems either, but its autohinter aligns stems' edges up and down, which this does not. That is what is left of the difference.
- **Subpixel is not switched on by anything yet:**
  - It is the `gui::glyphs::set_render` call's to make.
  - A setting for it belongs in the settings program (Track D's `settings.rs`).
  - The order of the stripes is assumed RGB.
- **The terminal's own drawing is Track B's:** it draws through `gui::glyphs`, so it has the new default; it is not changed here.
- **Darkening is the same for every weight:** a bold font's strokes are darkened as a regular's.

## Testing note

- Host:
  - `cd ttf && cargo test`: 16 in the library; `ime_words` 1; `text_quality` 5.
  - `cd gfx && cargo test`: 17, the sRGB tables and the blending among them.
  - `cd gui && cargo test`: 151, and toolkit_api 4: the toolkit's lock is unchanged.
- Boots, under the lock, on this branch's top (with browse-3 under it):
  - pass: `screen64-test`, `gui64-test`, `edit64-test`, `aarch64-gui-test`, `aarch64-test`;
  - `boot64-test`: once failed, then passed (bug 4).
