#!/usr/bin/env python3
"""Makes the fonts TheTaaJ carries (K43, K117; fonts/README.txt).

    python3 tools/make-fonts.py DEJAVU_DIR NOTO_DIR

DEJAVU_DIR holds Ubuntu's fonts-dejavu-core (DejaVuSansMono.ttf,
DejaVuSans.ttf); NOTO_DIR the .ttf and .ttc files of Ubuntu's
fonts-noto-core and fonts-noto-cjk (unpacked with dpkg-deb -x; nothing
need be installed). It needs fontTools (pip install fonttools).

It writes:
- fonts/DejaVuSansMono.ttf, fonts/DejaVuSans.ttf: built into the programs
  that draw text (the terminal is in the kernel's image), so subsets.
- fonts/disk/*.ttf: the fonts put on TaajFS, in /fonts, that a program
  loads the first time it needs one (K117, the user's decision of
  2026-11-30). One file a script; to add a language, add a file.

Every font is TrueType outlines (glyf), as TheTaaJ's rasteriser reads:
Noto Sans CJK is CFF, so its cubic curves are made quadratic here
(fontTools' cu2qu, within 2 font units of 1000 an em - a twentieth of a
pixel at the terminal's size). No hinting anywhere (the rasteriser does
not use it). The Indic and Thai fonts keep their shaping tables (GSUB,
GPOS, GDEF), which ttf's shaper applies; the others need none.
"""

import os
import sys

from fontTools import subset
from fontTools.pens.cu2quPen import Cu2QuPen
from fontTools.pens.ttGlyphPen import TTGlyphPen
from fontTools.ttLib import TTCollection, TTFont, newTable

HERE = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))


def span(a, b):
    return list(range(a, b + 1))


# Built in: what the terminal and the editor draw without a disk. Since
# K117 also Arabic's presentation forms (FB50-FDFF, FE70-FEFF), which
# script::arabic joins the letters with.
MONO = (span(0x20, 0x7E) + span(0xA0, 0x52F) + span(0x530, 0x58F) + span(0x600, 0x6FF) + span(0x10A0, 0x10FF)
        + span(0x1E00, 0x1FFF) + span(0x2000, 0x27BF) + span(0xFB50, 0xFDFF) + span(0xFE70, 0xFEFF) + [0xFFFD])
SANS = span(0x590, 0x5FF) + span(0x600, 0x6FF) + span(0x750, 0x77F) + span(0xFB1D, 0xFB4F) + span(0xFB50, 0xFDFF) + span(0xFE70, 0xFEFF)

# Shared by every Indic font: the dandas, ZWJ and ZWNJ, the dotted circle
# (drawn where a mark has no consonant), NBSP.
INDIC_COMMON = [0x20, 0xA0, 0x964, 0x965, 0x200B, 0x200C, 0x200D, 0x25CC]
DISK = [
    ("NotoSansDevanagari-Regular.ttf", span(0x900, 0x97F) + span(0xA8E0, 0xA8FF) + span(0x1CD0, 0x1CFF)),
    ("NotoSansBengali-Regular.ttf", span(0x980, 0x9FF)),
    ("NotoSansGurmukhi-Regular.ttf", span(0xA00, 0xA7F)),
    ("NotoSansGujarati-Regular.ttf", span(0xA80, 0xAFF)),
    ("NotoSansOriya-Regular.ttf", span(0xB00, 0xB7F)),
    ("NotoSansTamil-Regular.ttf", span(0xB80, 0xBFF)),
    ("NotoSansTelugu-Regular.ttf", span(0xC00, 0xC7F)),
    ("NotoSansKannada-Regular.ttf", span(0xC80, 0xCFF)),
    ("NotoSansMalayalam-Regular.ttf", span(0xD00, 0xD7F)),
    ("NotoSansThai-Regular.ttf", span(0xE00, 0xE7F)),
]


def han(text):
    return {c for c in text if 0x3400 <= ord(c) <= 0x9FFF or 0xF900 <= ord(c) <= 0xFAFF}


def double_byte(codec, first, last, low=0xA1, high=0xFE):
    out = set()
    for a in range(first, last + 1):
        for b in range(low, high + 1):
            try:
                out.add(bytes([a, b]).decode(codec))
            except UnicodeDecodeError:
                pass
    return out


def cjk_characters():
    """The characters of the CJK font: every Han character of GB 2312
    (6763, simplified Chinese), JIS X 0208 (6355, Japanese) and Big5's
    frequent level (5401, traditional Chinese) - 10269 together; KS X
    1001's 2350 Hangul syllables (all Korean text in practice: the 11172
    there are are made of jamo nobody writes); kana, CJK punctuation and
    symbols, Hangul jamo, the fullwidth forms."""
    chars = han(double_byte("gb2312", 0xB0, 0xF7)) | han(double_byte("euc_jp", 0xB0, 0xF4))
    big5 = set()
    for a in range(0xA4, 0xC7):
        for b in list(range(0x40, 0x7F)) + list(range(0xA1, 0xFF)):
            try:
                big5.add(bytes([a, b]).decode("big5"))
            except UnicodeDecodeError:
                pass
    chars |= han(big5)
    chars |= {c for c in double_byte("euc_kr", 0xB0, 0xC8) if 0xAC00 <= ord(c) <= 0xD7A3}
    codes = {ord(c) for c in chars}
    codes |= set(span(0x3000, 0x30FF) + span(0x3130, 0x318F) + span(0x31F0, 0x31FF) + span(0xFF00, 0xFFEF))
    return sorted(codes)


def options(layout):
    o = subset.Options()
    o.hinting = False
    o.name_IDs = ["*"]
    o.name_languages = ["*"]
    o.notdef_outline = True
    o.layout_features = ["*"] if layout else []
    if not layout:
        o.drop_tables += ["GSUB", "GPOS", "GDEF", "BASE"]
    o.drop_tables += ["VORG", "vhea", "vmtx", "DSIG", "meta"]
    return o


def cut(font, unicodes, layout):
    s = subset.Subsetter(options(layout))
    s.populate(unicodes=unicodes)
    s.subset(font)


def to_truetype(font):
    """CFF outlines to glyf: each cubic curve as quadratic ones."""
    order = font.getGlyphOrder()
    glyphs = font.getGlyphSet()
    glyf = {}
    for name in order:
        pen = TTGlyphPen(glyphs)
        glyphs[name].draw(Cu2QuPen(pen, 2.0, reverse_direction=True))
        glyf[name] = pen.glyph()
    font["loca"] = newTable("loca")
    table = font["glyf"] = newTable("glyf")
    table.glyphOrder = order
    table.glyphs = glyf
    del font["CFF "]
    maxp = font["maxp"] = newTable("maxp")
    maxp.tableVersion = 0x00010000
    maxp.numGlyphs = len(order)
    for field in ("maxPoints", "maxContours", "maxCompositePoints", "maxCompositeContours", "maxTwilightPoints",
                  "maxStorage", "maxFunctionDefs", "maxInstructionDefs", "maxStackElements", "maxSizeOfInstructions",
                  "maxComponentElements", "maxComponentDepth"):
        setattr(maxp, field, 0)
    maxp.maxZones = 1
    font["head"].glyphDataFormat = 0
    post = font["post"]
    post.formatType = 3.0
    post.extraNames = []
    post.mapping = {}
    font.sfntVersion = "\x00\x01\x00\x00"


def save(font, name):
    path = os.path.join(HERE, "fonts", name)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    font.save(path)
    print(f"{name}: {os.path.getsize(path)} bytes, {len(font.getGlyphOrder())} glyphs")


# On the disk (term-14): DejaVu Sans Mono's bold, oblique and bold
# oblique faces, for the terminal's bold and italic text - the same
# characters as the built-in regular face (MONO), loaded the first time
# a cell needs one (gui::glyphs). Made alone by `--mono-styles
# DEJAVU_DIR`, so the other fonts are not made again by a newer fontTools.
MONO_STYLES = ["DejaVuSansMono-Bold.ttf", "DejaVuSansMono-Oblique.ttf", "DejaVuSansMono-BoldOblique.ttf"]


def mono_styles(dejavu):
    for name in MONO_STYLES:
        font = TTFont(os.path.join(dejavu, name))
        cut(font, MONO, layout=False)
        save(font, os.path.join("disk", name))


def main():
    if sys.argv[1] == "--mono-styles":
        mono_styles(sys.argv[2])
        return
    dejavu, noto = sys.argv[1], sys.argv[2]
    for name, unicodes in [("DejaVuSansMono.ttf", MONO), ("DejaVuSans.ttf", SANS)]:
        font = TTFont(os.path.join(dejavu, name))
        cut(font, unicodes, layout=False)
        save(font, name)
    for name, unicodes in DISK:
        font = TTFont(os.path.join(noto, name))
        cut(font, unicodes + INDIC_COMMON, layout=True)
        save(font, os.path.join("disk", name))
    # Noto Sans CJK SC: the collection's third face (JP, KR, SC, TC, HK).
    collection = TTCollection(os.path.join(noto, "NotoSansCJK-Regular.ttc"))
    font = collection.fonts[2]
    assert font["name"].getDebugName(4) == "Noto Sans CJK SC", font["name"].getDebugName(4)
    cut(font, cjk_characters(), layout=False)
    to_truetype(font)
    save(font, os.path.join("disk", "NotoSansCJK-Regular.ttf"))
    mono_styles(dejavu)


if __name__ == "__main__":
    main()
