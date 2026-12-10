The fonts TheTaaJ carries (K43, K117; journal entry 228 and K117's).
All are made by one script, from Ubuntu's packages (unpacked with
dpkg-deb -x; nothing need be installed), with fontTools (from PyPI):

  python3 tools/make-fonts.py DEJAVU_DIR NOTO_DIR

DEJAVU_DIR holds fonts-dejavu-core's DejaVuSansMono.ttf and DejaVuSans.ttf
(/usr/share/fonts/truetype/dejavu); NOTO_DIR the .ttf files of
fonts-noto-core (20201225) and NotoSansCJK-Regular.ttc of fonts-noto-cjk
(20240730). The script says what each font is made of; to add characters
or a language, change its lists and run it again on the originals.

Built in - fonts/DejaVuSansMono.ttf, fonts/DejaVuSans.ttf (licence:
LICENSE-DejaVu.txt). The terminal is built into the kernel's image, and
whole the two fonts are 1.1 MB: they pushed the image past what the UEFI
loader can place below the firmware's memory. So they keep only what
TheTaaJ draws with them, and no hinting (TheTaaJ's rasteriser does not
use it); their name tables, with the copyright and licence notices, are
kept.
  DejaVu Sans Mono: Latin (with its extensions), Greek, Cyrillic,
  Armenian, Georgian, Arabic and its presentation forms (U+FB50-FDFF,
  U+FE70-FEFF: the joined shapes script::arabic gives, since K117),
  punctuation, currency, letterlike symbols, arrows, mathematics,
  technical symbols, box drawing, blocks, shapes, dingbats.
  DejaVu Sans: what the first has not of those scripts - Hebrew, more
  Arabic, its presentation forms.

On the disk - fonts/disk/*.ttf (licences: LICENSE-OFL.txt for Noto,
LICENSE-DejaVu.txt for DejaVu; both put in /fonts with them), 4.7 MB. Put in
/fonts on a disk by tools/put-fonts.sh (make run64's disk has them). A
program that draws text loads one the first time it meets a character
the built-in fonts do not have (gui::glyphs; taaj::fonts reads them
through the program's file service): the user's decision of 2026-11-30,
so that the kernel's image does not carry them. One file a script:

  DejaVuSansMono-Bold.ttf, -Oblique.ttf, -BoldOblique.ttf
                              (term-14) 236, 169 and 171 KB: the
                              terminal's bold and italic, the same
                              characters as the built-in regular face
                              (make-fonts.py's MONO), no hinting; from
                              fonts-dejavu-core 2.37 (334, 253 and 255 KB
                              whole). Made alone by
                              make-fonts.py --mono-styles DEJAVU_DIR.
                              Loaded when the terminal is idle after
                              text in the style was drawn; until then,
                              or if one is missing or damaged, bold and
                              italic are made from the regular face.
  NotoSansCJK-Regular.ttf     3.4 MB, 13155 glyphs: Noto Sans CJK SC's
                              Chinese characters - every one of GB 2312
                              (simplified), JIS X 0208 (Japanese) and
                              Big5's first level (traditional), 10269 -
                              KS X 1001's 2350 Hangul syllables, kana,
                              CJK punctuation, the fullwidth forms. Its
                              outlines were CFF (cubic curves); they are
                              made TrueType's quadratic ones here, within
                              2 units of the 1000 to an em (fontTools'
                              cu2qu). No shaping tables: it needs none.
  NotoSans{Devanagari,Bengali,Gurmukhi,Gujarati,Oriya,Tamil,Telugu,
  Kannada,Malayalam}-Regular.ttf, NotoSansThai-Regular.ttf
                              each script's block, the dandas, ZWJ and
                              ZWNJ, the dotted circle; with their shaping
                              tables (GSUB, GPOS, GDEF), which ttf::shape
                              applies (checked against HarfBuzz:
                              tools/shaping-reference.py,
                              ttf/tests/shaping.txt).
