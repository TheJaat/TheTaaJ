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

The proportional families (k235-fonts-2) - fonts/sans/*.ttf and
fonts/serif/*.ttf, 3.4 MB, put by tools/put-fonts.sh in /fonts/sans and
/fonts/serif (directories of their own: the terminal and the toolkit
look only at /fonts' own files). For programs that ask for a family:
NetSurf's sans-serif and serif (libc's taaj_fonts_load_family). Whole
and unchanged, not cut by make-fonts.py: copied from Ubuntu's
fonts-dejavu-core and fonts-dejavu-extra 2.37-8build1
(/usr/share/fonts/truetype/dejavu), each file's MD5 the one the
package's own list (dpkg's md5sums) gives. Licence: LICENSE-DejaVu.txt
(Bitstream Vera, and Arev for DejaVu Sans's glyphs from it), put in each
directory with them. Their SHA-256:

  sans/DejaVuSans.ttf             759720 bytes, from fonts-dejavu-core
      b4c632e3cdf9acc7f28758fb5a323c8524d7fc6660d46904d9b6cbe2809c419c
  sans/DejaVuSans-Bold.ttf        708920 bytes, from fonts-dejavu-core
      e1d733afbbfce842a1b43dced0c9885a76a4e67290dc7e690c4e9b76ebfc7d23
  sans/DejaVuSans-Oblique.ttf     637648 bytes, from fonts-dejavu-extra
      e6bb3d31b3afd8070753da4bac76ac6f97d99743d0bf070d7fe01336a1f1ae42
  sans/DejaVuSans-BoldOblique.ttf 645600 bytes, from fonts-dejavu-extra
      db536b2436d5823489aec205adfaee70629633dbe6c5c2d135ac6934e522e905
  serif/DejaVuSerif.ttf           380660 bytes, from fonts-dejavu-core
      a52c2a69dfc93d0b511b98c1019a57eb3d6a62d328bdf1387f00851b02e3a315
  serif/DejaVuSerif-Bold.ttf      356668 bytes, from fonts-dejavu-core
      3f704f75238454f68a8202e5098cb0687887480dd63d3dc20b34bdbdfa9d9f3f

DejaVu Sans Mono's four faces (webkit-1) - fonts/mono/*.ttf, 1.2 MB, put
by tools/put-fonts.sh in /fonts/mono: whole and unchanged, for WebKit's
monospace through Fontconfig (ports/fontconfig/fonts.conf; the
terminal's faces at the top of /fonts are cut to its characters, and
Fontconfig is told to pass them over). Copied from Ubuntu's
fonts-dejavu-mono 2.37-8build1 (/usr/share/fonts/truetype/dejavu), each
file's MD5 the one the package's own list gives. Licence:
LICENSE-DejaVu.txt, put in the directory with them. Their SHA-256:

  mono/DejaVuSansMono.ttf             343140 bytes
      a54dca07c76d6289e717e75e0a58c0128f6d7269ef3faf76417c9d7d3bba37ab
  mono/DejaVuSansMono-Bold.ttf        334268 bytes
      2d67eed9b325ee2e69f906ce4f3f6264d5105230a13352c8494daad4f17b12c8
  mono/DejaVuSansMono-Oblique.ttf     253448 bytes
      a033f17e7e42934146337ab2858f7bae5e10c59708d810f1fca0bc81dd543cae
  mono/DejaVuSansMono-BoldOblique.ttf 254960 bytes
      3e19ce950e77f59d5d3607c4a4ed6a5152933f88937a4e0e7586ee5d5319aa5c

DejaVu Serif's italic faces are left out (they are fonts-dejavu-extra's
too, 0.7 MB): its italic is made from the regular and bold faces.
