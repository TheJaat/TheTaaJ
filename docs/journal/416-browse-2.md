# browse-2: a CSS subset, pictures and forward for TheTaaJ's own reader (K235)

K235's next step for `browse` (browse-1 read HTML with no CSS and showed a picture's `alt` text): the page's own style, in a subset a small reader can keep exact, and its PNG and JPEG pictures through the system's decoders.

## What changed

- **`html::css` (new):**
  - **The sheets:** `Sheet::add` reads a sheet's rules. `Sheet::linked` gives a page's `<link rel="stylesheet">` hrefs for the caller to read; `Sheet::add_styles` adds its `<style>` elements after them; `Sheet::compute` gives every element's `Computed` style.
  - **Selectors:** a type, a class, an id, compounds of them, lists, and the descendant combinator. A rule with any other selector (`>`, `:hover`, attributes) applies to nothing.
  - **The cascade:** specificity (ids, classes, types), then order; an element's `style` attribute over every sheet.
  - **Read past, as a browser does:** comments, at-rules (`@media { ... }`, with their nested braces), unknown properties, and values not understood (`var(--x)`, a unitless length).
  - **Properties:**
    - `color`;
    - `background`/`background-color` (the shorthand's first colour);
    - `font-size` (px, em, %, pt, and the keywords small to xx-large);
    - `font-weight` (bold, normal, a number: 600 and over is bold);
    - `margin`/`padding`, the shorthands spread over one to four sides, and each side's own;
    - `display` (block, inline, none; list-item, flex and grid as block; inline-block as inline);
    - `width`.
  - **Values:** colours as #rgb, #rrggbb, `rgb(r, g, b)` or 17 basic names. Lengths as px, em (and rem), %, pt, 0 and auto, kept as integers (hundredths of an em): no floating point in a no_std crate.
- **`html::layout`:**
  - `layout_with(document, width, measure, pictures, sheet)`. `layout` is that with the document's own `<style>`s and no pictures, so the default look is as before.
  - The defaults first, then the page's CSS over them:
    - the colour (`Item::Text::color`) and bold (`Item::Text::bold`; headings, `b`, `strong` and `th` are bold by default);
    - the font size, as a scale: `FONT_PX` is 8 pixels a step, so 16px is the body's scale 2, rounded, from 1 to 6;
    - `display`.
  - A block's box: its margins (left and right shift it; top and bottom replace the default ones, still collapsing); its padding; its `width` (the content's, wrapping at it); and a background, `Item::Box`, put in the items before what is in it, so it is drawn under. A block with a background or vertical padding takes the margin owed before it at once, so its box starts below that margin.
  - Lines wrap at the containing block's right edge (`Style::right`), not the page's.
  - **Pictures:** `Item::Image` is set inline like a word. Its size, in order of precedence: CSS's `width`, the `width`/`height` attributes, then the picture's own size (the caller's `Pictures`). The other side keeps its proportion, and a picture is never wider than the line. A picture in a link is one of its boxes. With no picture, the `alt` text is set as before.
- **`browse`:**
  - It reads the page's linked sheets from the site, as it follows links (`resolve`: nothing off the machine, nothing above the root), then the page's own sheets.
  - It reads and decodes its pictures (`image::decode`; at most 16 a page, 2 MiB a file, 4096 pixels a side), fits each to its place once a layout (`Picture::fitted`, never enlarged), and draws it with `draw_picture`.
  - It draws the backgrounds first, then the chosen link's highlight, then the text: in its CSS colour, and bold as a second copy a pixel to the right.
  - **Back and forward:** Backspace or Left goes back, Right goes forward. A link followed empties the forward list, as a browser's does.
  - It logs each picture's size and `PAGE: N style sheet(s) linked, R CSS rules in all, P picture(s)`, and the page line has a `styled` time.
- **The site:** `user/www/look/` is a page with a look:
  - a linked sheet (`look.css`: a banner with a background, padding and a 24px heading) and its own `<style>`;
  - a hidden paragraph, a box 200px wide, a style attribute;
  - a PNG made for it (`tile.png`: 64x32, its halves #E03030 and #3060E0) and a JPEG (`photo.jpg`, the image crate's `base444.jpg`, 29x37, shown 58 wide).

  It is in `SITE_FILES`, and `put-site` makes `www/look`.
- **Tests:**
  - **Host:** `html/tests/css.rs`, eight tests:
    - values;
    - selectors, specificity, order and the style attribute;
    - linked sheets before the page's own;
    - shorthands;
    - colour, weight, size and display in the layout;
    - a box's margin, padding, width and background, and its place in the items;
    - pictures at each kind of size, in a link, and missing;
    - the site's look page laid out from its real files.
  - **Boot:** gui-test.sh's last boot:
    - Right after Backspace: `forward to /www/about/index.html`;
    - the look page: both pictures decoded at their sizes, one linked sheet and two pictures, its title;
    - a screendump that must hold at least 5000 pixels of the banner's #1E5A3C, 1000 of each of the PNG's colours, and 3000 of the box's #303848.

## Why this way

| Decision | Chosen | Rejected, and why |
|---|---|---|
| How much CSS | The properties above, exactly; the rest read past | A partial "everything" (floats, positioning, flex): wrong in ways no test pins down. NetSurf's engine is the step that brings all of CSS (docs/browser.md) |
| Font sizes | A scale of the bitmap font, 8px a step, rounded | Exact pixel sizes: the reader's font is a bitmap at whole scales; TrueType text in pages is the port's (step 4) |
| Numbers | Integers (hundredths of an em) | `f32` parsing in no_std: more code, nothing gained at these sizes |
| Pictures | Decoded by browse, sized by a callback | The layout reading files: the crate has no machine in it and is tested on the host |
| Forward | Right (and Left as back) | Alt+Left/Right: the key reader browse uses does not read Alt |

## Bugs

1. **`th` lost its cell spacing when bold was added.**
   - **Evidence:** a compiler warning, "unreachable pattern", on the `"td" | "th"` arm.
   - **Cause:** the new `"th" | "b" | "strong"` arm came first and took every `th`.
   - **Fix:** `th`'s bold is set in its own cell arm.
   - **Proof:** no warning, and `samples.rs`'s table test passes.
2. **The boot test's screendump would have been taken before the look page was drawn.**
   - **Evidence:** reading the steps: `see:[browse],/www/look/index.html:` matches browse's sheets-and-pictures line, which comes before the layout and the drawing.
   - **Cause:** two log lines start with the page's path.
   - **Fix:** the step waits for the page's title, which only the line after drawing has, then a monitor command's 0.2 s.
   - **Proof:** written before any boot; see Testing.

3. **gui-test expected the JPEG's size as height by width.**
   - **Evidence:** the full run on ime-2's top: gui64-test said "browse did not decode the look page's JPEG". The log had `[browse] picture /www/look/photo.jpg: 37x29`, and the page said `2 picture(s)`.
   - **Cause:** the check was written as 29x37. The file is 37 wide and 29 high (its SOF0 header, and `file`), and browse logs width by height, as it does for tile.png (64x32). The decoder was right.
   - **Fix:** the check expects 37x29, with a comment.
   - **Proof:** the rest of gui-test's checks, the screendump's colours among them, passed against that same log. gui64-test passes on the stack (see Testing).

## Limits

- **No inherited CSS but colour, weight and size**, as CSS's inherited properties are. Backgrounds are on blocks only: an inline element's background is read and not drawn.
- **A picture is never enlarged** (`fitted`): one asked bigger than its file is drawn at its own size in a bigger place.
- **No `:root`, no custom properties:** the site's own `style.css` uses both, so the front page looks as before.

## Testing note

- Host: `cd html && cargo test` (samples 11, css 8).
- Boots: see Testing notes.
