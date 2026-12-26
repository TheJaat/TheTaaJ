# k235-fonts-1 (K235, step 4): NetSurf draws its text with TheTaaJ's TrueType rasteriser

*Journal entry · TheJat-WSL, 2026-12-23. On k235-web-1 (c58891be0). TheTaaJ: ttf (a `c` feature: src/c.rs, Cargo.toml, lib.rs's list), libc (Cargo.toml, lib.rs, font_files.rs, include/taaj/font.h), ports/netsurf (taaj-font.c, netsurf-taaj.patch, Makefile.config, UPSTREAM), tools/build-netsurf.sh, tools/unsafe-check.sh, the Makefile (kernel64-test's ttf line, netsurf64-test's comment), Cargo.lock (libc's new dependency), docs/browser.md. TheKernel `k235-fonts-1`: kernel64/scripts/netsurf-test.sh and netsurf-check.py. K235's fourth step, after k235-web-1 (http, https, PNG and JPEG).*

## Why

M8's browser test should read like a browser. Until now NetSurf drew every page in its framebuffer front end's built-in bitmap font: 8 x 16 cells, ASCII and a little more, each pixel all or nothing, and bold and italic only as that font's own variants. docs/browser.md chose `ttf` for NetSurf's text, the rasteriser the desktop, the terminal and the toolkit already use, with the fonts TheTaaJ already carries. A C program could not reach it, so this branch adds a C API for it in libc, as k235-web-1 did for TLS and the image decoders, and a NetSurf font back end over that API.

## What changed

- **`taaj/font.h`**, a C API in libc (ttf/src/c.rs, the crate's new `c` feature, plus libc/src/font_files.rs for the one call that reads files):
  - **The fonts:** `taaj_fonts_new(cache_bytes)` starts with the two built-in fonts, `ttf::embedded`'s DejaVu Sans Mono and then DejaVu Sans.
    - `taaj_fonts_load(fonts, dir)` offers every `*.ttf` file in a directory, in byte order (`TAAJ_FONT_DIR` is `/fonts`, where tools/put-fonts.sh puts them). Only each file's table directory and `cmap` are read at this point, with pread.
    - The whole file is read the first time it is wanted. A face whose name says a style (`-Bold`, `-Oblique` or `-Italic`, or both) is read when text in that style is first measured or drawn. Any other font is read when it is the only one with a character (CJK, the Indian scripts, Thai). This is how `gui::glyphs` reads fonts.
    - `taaj_fonts_add(fonts, style, data, length)` adds a whole font file. `taaj_fonts_note` gives what happened, in words: `font /fonts/NAME loaded`, or why a font was left out. `taaj_fonts_cached` gives the bytes the cache holds, and `taaj_fonts_free` frees the fonts.
  - **Measuring and drawing:**
    - `taaj_font_width`.
    - `taaj_font_position`: the boundary nearest x. Of two as near, it gives the earlier.
    - `taaj_font_split`: NetSurf's split, at the last space before the text passes x. It never splits at the first byte, and gives `length` when there is no split.
    - `taaj_font_next(fonts, style, size, text, length, at, &glyph)`: one character's glyph (coverage, left, top, width, height, advance), and the offset of the next character.
    - All of them go through the same glyphs: a string is exactly as wide as the pen moves when it is drawn.
  - **Styles:** a request uses the face whose style is the most of the one asked for (bold italic, then bold or italic, then regular), and the face must not be of a style not asked for.
    - What the chosen face lacks is made: bold is drawn again `max(1, size/16)` pixels to the right, and its advance grows by as much. Italic shifts each row right by a fifth of its height above the baseline, blended between two pixels. These are `gui::glyphs`' ways.
    - Glyphs are drawn with `Render::DEFAULT` (light hinting and stem darkening), as on the desktop.
  - **Inputs not trusted:**
    - **UTF-8:** a byte that does not start a well-formed sequence is U+FFFD and takes one byte. That covers overlong forms, surrogates, sequences past U+10FFFF and cut ones.
    - **Characters:** one that no font has is a hollow box (half an em by seven tenths). Controls, zero-width spaces and joiners, direction marks, the word joiner and the BOM take no room.
    - **Sizes:** a size of 0 or less draws nothing, and a size above `TAAJ_FONT_SIZE_MAX` (256, `ttf::SIZE_MAX`) is drawn and measured at 256.
    - **Font files:** a file that is not a TrueType font this crate reads is refused; `ttf::Font::parse` checks every table against the file. A file over `TAAJ_FONT_FILE_MAX` (32 MiB) is refused too. A glyph whose data is broken is drawn as the box.
    - **Counts:** at most `TAAJ_FONT_FONTS_MAX` (64) fonts are held, and at most 16 notes.
  - **The cache:** glyphs are kept by character, size and style, at most `cache_bytes` bytes in all. Each glyph costs its coverage plus 64 bytes. The bound is held between 64 KiB and 64 MiB, and 0 means 2 MiB. The least recently used glyph goes first, never the one just drawn. Adding or loading a font empties the cache, since a character may now be drawn by another face.
  - libc/src/font_files.rs checks at every build that the header's numbers and `sizeof(taaj_glyph)` (32) match the crate's. libc.a is 4,119,850 bytes with the ten new names. The fonts are not linked into C programs that do not call the API: sh and df carry no DejaVu strings.
- **NetSurf's font back end** (ports/netsurf/taaj-font.c, which build-netsurf.sh copies to netsurf/frontends/framebuffer/font_taaj.c). Makefile.config's `NETSURF_FB_FONTLIB := taaj` builds it in place of font_internal.c. The front end's Makefile already builds `font_$(NETSURF_FB_FONTLIB).c`, and generates the bitmap font only for `internal`.
  - **The layout table:** width, position and split call the API. Bold is a weight of 700 or more; italic is CSS's italic or oblique. The size is CSS's points at the browser's DPI, rounded to pixels, as font_freetype.c computes it.
  - **Drawing:** `fb_font_plot` draws each glyph's coverage with libnsfb's `nsfb_plot_glyph8`, which alpha-blends the text's colour onto the page. The text is anti-aliased.
  - **The patch:** under `WITH_TAAJ`, font.h declares `fb_font_plot` (and does not include font_internal.h), framebuffer.c's text plotter calls it, and fbtk/text.c sizes its widgets' font as it does for FreeType.
  - **Output:** NetSurf prints `[netsurf] fonts: TrueType, DejaVu Sans Mono built in, N more from /fonts` at its start, and `[netsurf] font /fonts/NAME loaded` when it loads a font.
  - **Every CSS family is DejaVu Sans Mono** (bold and oblique faces from /fonts). The only Latin TheTaaJ carries is in that face. The built-in DejaVu Sans is a subset with Hebrew and Arabic only (fonts/README.txt). A proportional face would be a new font on the disk, which this branch does not add.
  - The binary is 3,780,672 bytes, up from 3,505,360: the two built-in fonts are 277,124 bytes, less the bitmap font, which is gone.
- **netsurf64-test** (TheKernel's netsurf-test.sh and netsurf-check.py) now tests the text:
  - The disk has /fonts, put by tools/put-fonts.sh as on every disk with a desktop. It is 24 MiB, up from 16.
  - The page gets `<meta charset="utf-8">` and a line `<b>Bold</b>, <i>italic</i> and 中文.`.
  - The log must have the TrueType start line, and the loading of DejaVuSansMono-Bold.ttf (for the bold h1), DejaVuSansMono-Oblique.ttf and NotoSansCJK-Regular.ttf. It must have no font left out.
  - The heading must be anti-aliased: at least 8 grey levels in at least 30 pixels above the block. The bitmap font has none. The existing checks stay.
- kernel64-test runs `cd ttf && cargo test --features c`. tools/unsafe-check.sh lints ttf with `c`.

## Bugs

1. **Position's ties at one x disagreed with its own documentation** (found while reading the mutants that survived).
   - Evidence: `taaj_font_position` was documented as "the earlier of two as near". At a zero-width character, where two boundaries share an x, it gave the later one (`if x < after`).
   - Fix: `if x <= after`. The earlier boundary is given, and every other answer is unchanged.
   - Proof: `positions_and_splits_by_hand` checks `a\u{200b}b` at a's width (offset 1). The mutant back to `<` is caught.
2. **Several measuring and bound mutants survived the first tests** (found by mutants). They were LRU as FIFO, no file size limit, style bits past the two kept, a tie given the later boundary, `split` breaking at the width or at a space at byte 0 or at the first space, and either half of `find`'s style choice.
   - Fixes, all in the tests:
     - a draw counter (`draws`), and the LRU test asserts that 'A' was drawn once;
     - a real font padded past 32 MiB, which parses, is refused;
     - the cache is the same after a style with stray bits;
     - hand-made ties and splits (`positions_and_splits_by_hand`);
     - a leading space in the consistency strings;
     - a regular face added after the bold one leaves bold to the bold face;
     - a face only of italic draws only italic.
   - Proof: all 38 mutants are caught (the table below).
3. **Mutants that cannot be caught** (dropped, not counted): a lead byte of C0 or C1 accepted, F5 to F7 accepted, and `taaj_font_next` capping its offset at `length`. The first two give values below 0x80 or past U+10FFFF, which the overlong check and `char::from_u32` already refuse. For the third, `decode` never goes past the text. The cap was removed as dead code.
4. **No new warnings in NetSurf's build.** font_taaj.c and fbtk/text.c compile with only the `-Wimplicit-fallthrough=3` option line that every NetSurf file prints. framebuffer.c's five `-Wcast-align` lines are the release's own. The log has 209 warning lines, against 212 before: font_internal.c and the generated bitmap font are no longer compiled.

## Tests

On the host, 2026-12-23 (no boot in this session; the boot test is for the tester):

| What | Result |
|---|---|
| `cd ttf && cargo test --features c` | 33 + 4 + 5 pass (17 new, in src/c.rs). They check that measuring agrees with drawing for ASCII at sizes 1 to 48, Latin-1 in all four styles, and CJK through a font offered from fonts/disk. For each string, the pen's end equals the width, the ink stays near the pen's path, every boundary is found again by position, and position and split give boundaries and their x. Without the CJK font the CJK is boxes, and an offered font that cannot be read is left out with a note. Style faces are read only when their style is drawn, and the made styles are bold one pixel wider and italic as wide. Zero-width characters and sizes 0, -1 and INT_MIN draw and measure nothing. Huge sizes (2^20, 2^30, INT_MAX) are measured as 256. Broken UTF-8 gives one U+FFFD per bad byte. Empty, garbage, cut, CFF and past-the-end fonts are refused, and a font with random glyph data draws boxes or glyphs, never a crash. NULL fonts, text and glyph are handled. The cache bound is clamped at both edges, the cache stays under 64 KiB at sizes 80 to 160 with the same widths as an unbounded cache, its byte count adds up, the least recently used glyph goes first, and a single glyph above the bound is kept alone. The 64-font limit holds. The made bold and italic are checked pixel by pixel |
| `make libc64`, `make cprogs64` | built; the ten names in libc.a (nm); C programs link as before, without the fonts |
| taaj/font.h with the host's cc (`-std=c11 -Wall -Wextra -Werror -pedantic`) and c++ (`-std=c++17`) | no warning; `sizeof(taaj_glyph)` is 32 |
| `make netsurf64` | built, 3,780,672 bytes, no home directory in its strings; no new warning (bug 4) |
| `make netsurf-input-test` | `11167 checks, 0 failed`, as before |
| clippy's undocumented_unsafe_blocks and missing_safety_doc on ttf (`--lib --features c`) and libc; plain clippy on ttf's lib and tests with `c` | none |
| `cargo tree --locked` in ttf, gui, protocols, tools/mkimedict, net, fuzz | their lockfiles unchanged; only the top Cargo.lock gains libc's `ttf` |
| netsurf-test.sh with a stub qemu-boot.sh (it writes the boot's lines and puts a screen on the real disk the script made, the fonts on it by the real put-fonts.sh). The screen is the test page drawn by a scratch program through taaj/font.h's calls, as font_taaj.c draws it | passes: the heading has 220 grey levels in 1202 pixels. Each failure mode fails with its own reason: the same page with every pixel all or nothing, as the bitmap font draws (`the heading is not anti-aliased: 0 grey levels`), no TrueType start line, no bold, oblique or CJK font loaded, and a font left out. The disk holds NotoSansCJK-Regular.ttf byte for byte |

Mutants, each applied alone, with ttf's `c::` tests run. All 38 are caught:

| Check | Mutant |
|---|---|
| the cache's bound | no lower clamp; no upper clamp; 0 is the least, not the default |
| the size | no upper clamp; 0 drawn as 1; 1 drawn as nothing |
| the cache | never evicts; the entry cost not counted; evicts the one just drawn; FIFO, not LRU; bytes not given back on eviction |
| the fonts' bounds | no limit on fonts; the limit one off; no file size limit |
| zero width | U+200B takes room; U+2065 taken as zero-width |
| the notes | unbounded |
| the style | bits past the two kept in the cache key |
| UTF-8 | overlong forms accepted; continuation bytes not checked |
| width | the pen not moved |
| position | the later of two as near; always the earlier; always the later; the later of two at one x |
| split | a space at byte 0 taken; breaks at the width, not past it; the first space kept, not the last; the width after the space given |
| next | the advance not given |
| made bold | the advance not grown; drawn again a pixel short; no one-pixel minimum |
| made italic | the left edge not moved |
| face choice | fewer style bits not preferred; a face of another style used; style faces never loaded |
| the box | no side bearing |

Not tested here: anything in a boot. font_taaj.c runs only on TheTaaJ, so the boot test is its test, and its every call is one of the API's tested above. `taaj_fonts_load` (libc's directory listing and pread) runs only on TheTaaJ too. It reads the character map the way the host tests' `map_of` does.

## Testing note

- **Automated:**
  - The host tests: `make kernel64-test` runs them, or by hand `cd ttf && cargo test --features c`.
  - `make netsurf64-test` (one boot, x86_64, about a minute). The script:
    - makes a new 24 MiB disk with /bin/netsurf, /bin/sh, /share/netsurf, /fonts (tools/put-fonts.sh) and the page /www/t.html, which now also has a line in bold, italic and Chinese;
    - runs NetSurf headless as before.
    - It then checks the log for `[netsurf] fonts: TrueType`, and for `[netsurf] font /fonts/DejaVuSansMono-Bold.ttf loaded`, `...-Oblique.ttf loaded` and `NotoSansCJK-Regular.ttf loaded`, and that no font was left out.
    - netsurf-check.py checks the screen. As before: the orange block, the text above and below it, and white beside it. New: the heading's grey levels (at least 8 levels in 30 pixels; it prints how many).
    - On a failure it names the first check that failed. The screen is in `build/netsurf64.log.work/screen.ppm`.
  - netsurf-window64-test and netsurf-web64-test must still pass. Their disks have no /fonts, so their text is the built-in regular face with bold and italic made from it. Their checks look for dark pixels and for the pictures' and block's colours, not for a font's widths, and the line heights come from CSS, not from the glyphs.
- **By hand** (`NETSURF=1 make run64`, or `make run64` once `make netsurf64` has run; the run disk has /fonts):
  1. `netsurf https://example.com/` in a terminal: the text is smooth (anti-aliased), the heading bold, and line breaks fall between words at the window's edge.
  2. A page with Chinese, Japanese or Korean (for example `https://zh.wikipedia.org/`): the characters are drawn, not boxes. The terminal shows `[netsurf] font /fonts/NotoSansCJK-Regular.ttf loaded` once.
  3. Italic and bold text on a page: DejaVu Sans Mono's own oblique and bold faces.
  4. Select text on a page by dragging across a word: the selection's ends fall between the characters drawn.
  5. Hindi or Thai text: the characters are drawn, but not shaped (no conjuncts or reordering; see the limits).
- **Known limits:**
  - One family: every CSS family (serif, sans-serif, monospace) is DejaVu Sans Mono, because TheTaaJ carries no proportional Latin face.
  - No shaping (`ttf::shape` is not used yet): Indic conjuncts, Thai marks and Arabic joining are drawn character by character, and right-to-left text is drawn left to right.
  - No kerning, and advances are rounded to whole pixels per glyph.
  - Text larger than 256 pixels per em is drawn at 256, so it is smaller than its CSS box.
  - Emoji, and scripts no font on the disk has, are boxes.
