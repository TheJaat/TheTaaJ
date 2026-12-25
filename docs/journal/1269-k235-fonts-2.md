# k235-fonts-2 (K235): NetSurf's sans-serif and serif in DejaVu Sans and DejaVu Serif, and TrueType text in every NetSurf boot test

*Journal entry · TheJat-WSL, 2026-12-23. On k235-fonts-1 (9da194939). TheTaaJ: fonts (sans/ and serif/, new: six DejaVu files; README.txt, LICENSE-DejaVu.txt), ttf/src/c.rs (families), libc (font_files.rs, include/taaj/font.h), ports/netsurf (taaj-font.c, UPSTREAM), tools/put-fonts.sh, the Makefile (netsurf64-test's comment), docs/browser.md. TheKernel `k235-fonts-2`: kernel64/scripts/netsurf-test.sh, netsurf-window-test.sh, netsurf-window-check.py, netsurf-web-test.sh, netsurf-web-check.py. The two gaps k235-fonts-1 left.*

## Why

k235-fonts-1 drew NetSurf's text with TheTaaJ's TrueType rasteriser, but every CSS family was DejaVu Sans Mono. The Latin TheTaaJ carried was in that face only, so a page read like a terminal. And only netsurf64-test's disk had /fonts: netsurf-window64-test and netsurf-web64-test ran with the built-in face alone, and checked nothing about the text. This branch adds the proportional faces, maps CSS's families onto them, and makes every NetSurf boot test run, and check, the TrueType path.

## What changed

- **The fonts** (fonts/sans, fonts/serif; fonts/README.txt has each file's size, SHA-256 and package):
  - DejaVu Sans, DejaVu Sans Bold, Oblique and Bold Oblique, plus DejaVu Serif and DejaVu Serif Bold, are 3.4 MB in all.
  - They are whole and unchanged, copied from Ubuntu's fonts-dejavu-core and fonts-dejavu-extra 2.37-8build1. That is the source the repository's other DejaVu files already come from, and the same 2.37 release. Each file's MD5 matches the package's own list (dpkg's md5sums).
  - DejaVu Serif's two italic faces (0.7 MB) are left out: serif italic is made by slanting the regular and bold faces.
  - **The licence:**
    - It is Bitstream Vera's, which is free to redistribute, the same as for the files already carried. I checked the exact text in each file's name table (ID 13), which is DejaVu's own LICENSE.
    - DejaVu Sans also has glyphs from Tavmjong Bah's Arev fonts (its copyright notice says so). They are under the Arev licence, which has the same terms as Bitstream Vera's with Arev's names.
    - fonts/LICENSE-DejaVu.txt lacked that section (bug 1). It now ends with it, verbatim from the font, and its preface says what is in sans/ and serif/.
  - **tools/put-fonts.sh** puts them in `/fonts/sans` and `/fonts/serif`, each directory with LICENSE-DejaVu.txt. They are in directories of their own because the terminal and the toolkit (`gui::glyphs`) look only at /fonts' own files, so they are not changed by them. Every disk with a desktop gets them: the run disks (128 MiB) and the test disks (32 MiB) have room.
- **Families in taaj/font.h** (ttf/src/c.rs):
  - The style word gains a family in bits 8 to 15: `TAAJ_FONT_FAMILY(n)`, with `TAAJ_FONT_SANS` = 1 << 8 and `TAAJ_FONT_SERIF` = 2 << 8.
  - Family 0 is the built-in monospace faces and the fonts to fall back on, as before.
  - A face of another family is drawn only for that family, and before family 0's. Family 0's faces draw what the family has not (Chinese in a Sans paragraph is Noto Sans CJK's).
  - The choice: first the family's own faces, then family 0's; within each, the most of the style first; of two as good, the first.
  - A family's faces offered from a directory are read the first time text in the family is drawn in a style they fit, the regular one too. Family 0's regular fonts are still read only for a character only they have.
  - The cache is keyed by family as well. A family with no faces draws as family 0.
  - **libc:** `taaj_fonts_load_family(fonts, family, dir)` offers a directory's fonts as faces of a family, and `taaj_fonts_load` is now the family-0 case of it. `taaj_fonts_has_family` says whether a family has a face, loaded or offered.
  - The header adds `TAAJ_FONT_SANS_DIR` ("/fonts/sans") and `TAAJ_FONT_SERIF_DIR` ("/fonts/serif"). font_files.rs checks the new numbers against the crate's at every build.
- **NetSurf** (ports/netsurf/taaj-font.c):
  - It loads /fonts, then /fonts/sans as TAAJ_FONT_SANS and /fonts/serif as TAAJ_FONT_SERIF.
  - CSS's monospace is family 0 (DejaVu Sans Mono). Serif is DejaVu Serif, or DejaVu Sans if /fonts/serif has nothing. Sans-serif, cursive, fantasy and the default are DejaVu Sans. Without /fonts/sans, the shim falls back to family 0 by itself.
  - Its start line is now `[netsurf] fonts: TrueType, DejaVu Sans Mono built in, N more from /fonts, S sans-serif faces from /fonts/sans, R serif from /fonts/serif`.
  - The binary is 3,780,688 bytes: the fonts are on the disk, not in it.
- **The boot tests** (TheKernel):
  - **netsurf-test.sh:**
    - The page's line also has `<code>` and a serif span. The disk's fonts are now 8.1 MB, still on the 24 MiB disk.
    - The log must say 4 sans-serif faces and 2 serif, and that DejaVuSans.ttf, -Bold (the h1), -Oblique, DejaVuSerif.ttf and the CJK font were read. The DejaVu Sans Mono Bold and Oblique checks are gone: the page has no bold or italic monospace now.
    - netsurf-check.py is as before.
  - **netsurf-window-test.sh and netsurf-web-test.sh:**
    - The disk is 24 MiB, up from 16, with /fonts by put-fonts.sh. 3055 blocks (12 MB) are still free on the window test's disk.
    - The log must have the start line with the families' counts, and no font left out. The window test also requires DejaVuSans-Bold.ttf to be read (the h1), and the web test DejaVuSans.ttf (the paragraph).
  - **netsurf-window-check.py `first` and netsurf-web-check.py `pictures`:** text must be anti-aliased, with at least 8 grey levels in at least 30 pixels.
    - The window check looks at the heading's band above the block. The web check looks at the 70 pixels below the JPEG, where the paragraph is.
    - A grey on QEMU's screen is a pixel whose channels are within 12 of each other, with a mean from 16 to 239, so a 16-bit screen's rounding still counts.
    - All the old checks stay.

## Bugs

1. **The DejaVu licence file lacked the Arev licence** (found reading the new files' name tables, before anything was added; it is older than this branch).
   - Evidence: DejaVuSans.ttf's copyright (name ID 0) has "Copyright (c) 2006 by Tavmjong Bah", and its licence (ID 13) has an "Arev Fonts Copyright" section whose permission is conditional on its notice going with every copy. The repository's own fonts/DejaVuSans.ttf (the built-in subset, since K117) carries the same copyright, but fonts/LICENSE-DejaVu.txt had only the Bitstream Vera part: Debian's copyright file, from which it was taken, does not list Arev.
   - Fix: the Arev section is appended verbatim from the font's name table, and the preface says why it is there.
   - Proof: `grep -c Tavmjong fonts/LICENSE-DejaVu.txt` is 6 (the preface, the copyright and its terms), and put-fonts.sh puts the file in /fonts, /fonts/sans and /fonts/serif.
2. **Mutants on the families survived the first tests** (found by mutants). They were:
   - a face of another family used for monospace;
   - a later face as good taking the place of the first;
   - an offered font of another family read for a fallback;
   - `has_family` not counting offered fonts, or not masking the style's bits;
   - a family mask of two bits.
   - Fixes, in the tests:
     - `a_family_draws_only_for_itself`: a character that only DejaVu Sans has is a box in monospace and serif, before and after DejaVu Sans is read, and asking for it there reads no Sans file;
     - two regular Sans faces, where the first draws;
     - family 0x10, a face of it, and family 4 not there;
     - `has_family` on fonts offered and not read, and with the style's bits set.
   - Proof: all 17 are caught (the table below).
3. **No new warnings in NetSurf's build:** 209 warning lines, as for k235-fonts-1, and none from font_taaj.c but the option line every file prints.

## Tests

On the host, 2026-12-23 (no boot in this session; the boot tests are for the tester):

| What | Result |
|---|---|
| `cd ttf && cargo test --features c` | 36 + 4 + 5 pass (3 new, and 2 extended). They check that measuring agrees with drawing (width, pen, ink, every boundary, position, split) in all three families and four styles, for Latin, Latin-1 and CJK. In Sans and Serif, 'i' is less than half as wide as 'm'; in monospace they are equal. Each family and style draws its own face's glyph, compared with the face drawn alone: Sans in four faces, Serif and Serif Bold, and Serif italic as the regular face slanted, not a Sans or monospace oblique. Monospace is untouched. CJK in Sans and Serif comes from the fallback. An empty family draws as family 0. Only each family's regular face is read when the family is first drawn, and the other faces when their style is. The fonts-1 checks still hold; the stray-bits check now covers the bits above the family |
| `make libc64`, `make netsurf64`, `make netsurf-input-test` | built; `taaj_fonts_load_family` and `taaj_fonts_has_family` in libc.a; NetSurf 3,780,688 bytes with 209 warning lines (bug 3); 11167 checks, 0 failed |
| taaj/font.h with cc (`-std=c11 -pedantic -Werror`) and c++ (`-std=c++17`) | no warning; `TAAJ_FONT_SANS \| TAAJ_FONT_SERIF \| TAAJ_FONT_FAMILY(3)` is 0x300 |
| clippy's unsafe lints on ttf (`--features c`) and libc; plain clippy on ttf with `c` | none |
| netsurf-test.sh and netsurf-window-test.sh with a stub qemu-boot.sh. It writes the boot's lines and the screens, drawn by a scratch program through taaj/font.h as font_taaj.c draws them: Sans for text, Sans Bold for headings. The real put-fonts.sh puts the fonts on the real disk | both pass. The disks hold 4 Sans and 2 Serif files (counted on the disk). netsurf-test fails, each with its own reason, when the text is drawn all or nothing, when no Sans faces are found, when DejaVu Sans is not read, and when DejaVu Serif is not read. netsurf-window-test fails when the heading is drawn all or nothing (`not anti-aliased: 0 grey levels`), when no Sans faces are found, and when Sans Bold is not read |
| netsurf-web-check.py `pictures` on a screen made the same way: the PNG, base444's pixels below it, and the paragraph in DejaVu Sans | passes with 191 grey levels in 1441 pixels; the same text drawn all or nothing fails `the text below the JPEG is not anti-aliased`. netsurf-web-test.sh itself was not run against a stub: its server side needs netsurf-web-host.py and openssl, and its new lines are the same put-fonts and `said` lines as the window test's, checked with `sh -n` |

Mutants, each applied alone, with ttf's `c::` tests run. All 17 are caught:

| Check | Mutant |
|---|---|
| face choice | a face of another family used; family 0 not a fallback; style before family; style not ranked within a family; a later face as good wins |
| loading | a family's regular face not loaded with the family; family 0's regular fonts loaded at once; another family's faces loaded; an offered font of another family read for a fallback |
| the family kept | not in the cache's key; dropped by add; dropped by offer; lost when an offered face is loaded |
| has_family | offered not counted; loaded not counted; the style's bits not masked |
| the family's bits | the mask two bits wide |

Not tested here: font_taaj.c's mapping of CSS families, and `taaj_fonts_load_family`'s directory listing. Both run only on TheTaaJ; the boot tests' log lines (the families' counts, and which files were read) are their test.

## Testing note

- **Automated:**
  - The host tests: `make kernel64-test`, or `cd ttf && cargo test --features c`.
  - `make netsurf64-test` (one boot). The log must say `4 sans-serif faces from /fonts/sans, 2 serif from /fonts/serif`, and that `/fonts/sans/DejaVuSans.ttf`, `-Bold.ttf`, `-Oblique.ttf`, `/fonts/serif/DejaVuSerif.ttf` and `/fonts/NotoSansCJK-Regular.ttf` were loaded. The screen check is as before.
  - `make netsurf-window64-test` and `make netsurf-web64-test`: as before, plus the fonts' start line, DejaVu Sans read, no font left out, and the heading (window) or the paragraph (web) with at least 8 grey levels. On a failure the screens are kept as before (`build/netsurf-window64.log.1.ppm`, `build/netsurf-web64.log.1.ppm`, ...).
- **By hand** (`NETSURF=1 make run64`; the run disk has /fonts/sans and /fonts/serif after `make run-disk`):
  1. `netsurf https://example.com/`: the text is proportional (DejaVu Sans), not monospace; the heading is bold Sans.
  2. A page with serif text (for example a Wikipedia article's headings, or `<p style="font-family: serif">`): DejaVu Serif. Its italic is slanted, not a true italic.
  3. `<code>` or `<pre>`: still DejaVu Sans Mono.
  4. Chinese inside a Sans paragraph: Noto Sans CJK, as before.
  5. The terminal and the editor look as they did: they do not read /fonts/sans or /fonts/serif.
- **Known limits:**
  - DejaVu Serif has no true italic here, and there is no cursive or fantasy face (both are DejaVu Sans).
  - Every desktop disk gains 3.4 MB of fonts.
  - The rest is as in k235-fonts-1: no shaping, no kerning, sizes over 256 pixels per em drawn at 256.
