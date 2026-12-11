#!/usr/bin/env python3
"""Writes script/src/tables.rs (K117) from the Unicode Character Database.

    python3 tools/make-script-tables.py UCD_DIRECTORY > script/src/tables.rs

UCD_DIRECTORY holds Unicode 16.0's own files, from
https://www.unicode.org/Public/16.0.0/ucd/ : UnicodeData.txt,
EastAsianWidth.txt, ArabicShaping.txt, BidiBrackets.txt,
BidiMirroring.txt, IndicSyllabicCategory.txt, IndicPositionalCategory.txt,
Scripts.txt, PropList.txt.
Nothing else is read, so the tables are the same on any machine: a
Python's own unicodedata is of whatever version that Python is.

What is written (each a sorted list, looked up by binary search):
- BIDI: every character's bidirectional class (UAX #9), with the
  defaults the UCD gives unassigned characters (DerivedBidiClass.txt's
  header: R for the Hebrew blocks, AL for the Arabic ones, ...).
- KINDS: a character's cells (0, 1 or 2: East Asian Wide and Fullwidth
  are two, marks and format characters none) and whether it extends the
  cluster before it (a mark, a joiner, a variation selector).
- JOINING: Arabic joining types (ArabicShaping.txt; marks and format
  characters not listed there are transparent).
- FORMS: an Arabic letter's isolated, final, initial and medial
  presentation forms, from UnicodeData's decompositions of U+FB50-FEFF;
  LAM_ALEF: the lam-alef ligatures.
- MIRROR: the mirrored glyph's character (BidiMirroring.txt); BRACKETS:
  the paired brackets (BidiBrackets.txt), for rule N0.
- INDIC: from U+0900 to U+0DFF, each character's Indic syllabic and
  positional category; INDIC_SPLIT: the vowel signs that are two (their
  canonical decompositions, e.g. Bengali U+09CB = U+09C7 U+09BE).
- CATEGORY: every character's general category (UnicodeData; none is
  Cn), an index of CATEGORIES; SCRIPT: its script (Scripts.txt; none is
  Unknown), an index of SCRIPT_NAMES; WHITE_SPACE (PropList.txt) and
  ALPHABETIC (DerivedCoreProperties' rule: Lu, Ll, Lt, Lm, Lo, Nl and
  PropList's Other_Alphabetic). For patterns' \\p{...}, \\w, \\d, \\s
  (pattern/, edit-9).
"""

import sys
import os

BIDI_CLASSES = ["L", "R", "AL", "EN", "ES", "ET", "AN", "CS", "NSM", "BN", "B", "S", "WS", "ON",
                "LRE", "LRO", "RLE", "RLO", "PDF", "LRI", "RLI", "FSI", "PDI"]
JOINING = {"U": 0, "R": 1, "D": 2, "C": 3, "L": 4, "T": 5}
SYLLABIC = ["Other", "Avagraha", "Bindu", "Brahmi_Joining_Number", "Cantillation_Mark", "Consonant",
            "Consonant_Dead", "Consonant_Final", "Consonant_Head_Letter", "Consonant_Initial_Postfixed",
            "Consonant_Killer", "Consonant_Medial", "Consonant_Placeholder", "Consonant_Preceding_Repha",
            "Consonant_Prefixed", "Consonant_Subjoined", "Consonant_Succeeding_Repha", "Consonant_With_Stacker",
            "Gemination_Mark", "Invisible_Stacker", "Joiner", "Modifying_Letter", "Non_Joiner", "Nukta",
            "Number", "Number_Joiner", "Pure_Killer", "Register_Shifter", "Syllable_Modifier", "Tone_Letter",
            "Tone_Mark", "Virama", "Visarga", "Vowel", "Vowel_Dependent", "Vowel_Independent", "Reordering_Killer"]
POSITIONAL = ["NA", "Right", "Left", "Visual_Order_Left", "Left_And_Right", "Top", "Bottom", "Top_And_Bottom",
              "Top_And_Right", "Top_And_Left", "Top_And_Left_And_Right", "Bottom_And_Right", "Bottom_And_Left",
              "Top_And_Bottom_And_Right", "Top_And_Bottom_And_Left", "Overstruck"]
INDIC_FIRST, INDIC_LAST = 0x0900, 0x0DFF
# The general categories, in this order (an index in CATEGORY); Cn first,
# the default.
CATEGORIES = ["Cn", "Lu", "Ll", "Lt", "Lm", "Lo", "Mn", "Mc", "Me", "Nd", "Nl", "No", "Pc", "Pd", "Ps", "Pe",
              "Pi", "Pf", "Po", "Sm", "Sc", "Sk", "So", "Zs", "Zl", "Zp", "Cc", "Cf", "Cs", "Co"]


def lines(path):
    with open(path, encoding="utf-8") as f:
        for line in f:
            line = line.split("#", 1)[0].strip()
            if line:
                yield [field.strip() for field in line.split(";")]


def span(text):
    if ".." in text:
        a, b = text.split("..")
        return int(a, 16), int(b, 16)
    return int(text, 16), int(text, 16)


def ranges(values, default):
    """{code: value} to [(first, last, value)], runs of one value joined,
    the default left out."""
    out = []
    for code in sorted(values):
        value = values[code]
        if value == default:
            continue
        if out and out[-1][1] == code - 1 and out[-1][2] == value:
            out[-1][1] = code
        else:
            out.append([code, code, value])
    return out


def main():
    ucd = sys.argv[1]
    path = lambda name: os.path.join(ucd, name)

    # UnicodeData: categories, bidi classes, decompositions; its "First>"
    # and "Last>" lines are ranges.
    category, bidi, decomposition = {}, {}, {}
    first = None
    for fields in lines(path("UnicodeData.txt")):
        code, name = int(fields[0], 16), fields[1]
        if name.endswith("First>"):
            first = code
            continue
        codes = range(first, code + 1) if name.endswith("Last>") else [code]
        for c in codes:
            category[c] = fields[2]
            bidi[c] = fields[4]
        if fields[5]:
            decomposition[code] = fields[5]

    # Bidi classes of unassigned characters (DerivedBidiClass.txt, 16.0).
    defaults = []
    for a, b in [(0x0590, 0x05FF), (0x07C0, 0x085F), (0xFB1D, 0xFB4F), (0x10800, 0x10CFF), (0x10D40, 0x10EBF),
                 (0x10F00, 0x10F2F), (0x10F70, 0x10FFF), (0x1E800, 0x1EC6F), (0x1ECC0, 0x1ECFF), (0x1ED50, 0x1EDFF),
                 (0x1EF00, 0x1EFFF)]:
        defaults.append((a, b, "R"))
    for a, b in [(0x0600, 0x07BF), (0x0860, 0x08FF), (0xFB50, 0xFDCF), (0xFDF0, 0xFDFF), (0xFE70, 0xFEFF),
                 (0x10D00, 0x10D3F), (0x10EC0, 0x10EFF), (0x10F30, 0x10F6F), (0x1EC70, 0x1ECBF), (0x1ED00, 0x1ED4F),
                 (0x1EE00, 0x1EEFF)]:
        defaults.append((a, b, "AL"))
    defaults.append((0x20A0, 0x20CF, "ET"))
    full = {}
    for a, b, value in defaults:
        for c in range(a, b + 1):
            full[c] = value
    for c, value in bidi.items():
        full[c] = value
    # Noncharacters and default ignorables unassigned: BN.
    for c in list(range(0xFDD0, 0xFDF0)) + [p * 0x10000 + 0xFFFE for p in range(17)] + [p * 0x10000 + 0xFFFF for p in range(17)]:
        full.setdefault(c, "BN")
    bidi_ranges = ranges({c: BIDI_CLASSES.index(v) for c, v in full.items()}, 0)

    # Cells and clusters.
    wide = {}
    for fields in lines(path("EastAsianWidth.txt")):
        a, b = span(fields[0])
        if fields[1] in ("W", "F"):
            for c in range(a, b + 1):
                wide[c] = True
    for a, b in [(0x3400, 0x4DBF), (0x4E00, 0x9FFF), (0xF900, 0xFAFF), (0x20000, 0x2FFFD), (0x30000, 0x3FFFD)]:
        for c in range(a, b + 1):
            wide[c] = True
    kinds = {}
    for c in set(category) | set(wide):
        cat = category.get(c, "Cn")
        extend = cat in ("Mn", "Mc", "Me") or c in (0x200C, 0x200D) or 0xFE00 <= c <= 0xFE0F or 0x1160 <= c <= 0x11FF
        if cat in ("Mn", "Me", "Cf") or 0x1160 <= c <= 0x11FF or c == 0x200B:
            cells = 0
        elif wide.get(c):
            cells = 2
        else:
            cells = 1
        kinds[c] = cells | (4 if extend else 0)
    kind_ranges = ranges(kinds, 1)

    # Arabic joining.
    joining = {}
    for c, cat in category.items():
        if cat in ("Mn", "Me", "Cf"):
            joining[c] = JOINING["T"]
    for fields in lines(path("ArabicShaping.txt")):
        joining[int(fields[0], 16)] = JOINING[fields[2]]
    joining_ranges = ranges(joining, 0)

    # Presentation forms: [isolated, final, initial, medial], 0 for none.
    forms, lam_alef = {}, []
    which = {"<isolated>": 0, "<final>": 1, "<initial>": 2, "<medial>": 3}
    for code, text in decomposition.items():
        if not (0xFB50 <= code <= 0xFEFF):
            continue
        parts = text.split()
        if parts[0] not in which:
            continue
        letters = [int(p, 16) for p in parts[1:]]
        if len(letters) == 1:
            forms.setdefault(letters[0], [0, 0, 0, 0])
            if not forms[letters[0]][which[parts[0]]]:
                forms[letters[0]][which[parts[0]]] = code
        elif len(letters) == 2 and letters[0] == 0x0644 and letters[1] in (0x0622, 0x0623, 0x0625, 0x0627):
            lam_alef.append((letters[1], which[parts[0]], code))

    mirror = []
    for fields in lines(path("BidiMirroring.txt")):
        mirror.append((int(fields[0], 16), int(fields[1], 16)))
    brackets = []
    for fields in lines(path("BidiBrackets.txt")):
        brackets.append((int(fields[0], 16), int(fields[1], 16), 1 if fields[2] == "o" else 0))

    syllabic, positional = {}, {}
    for fields in lines(path("IndicSyllabicCategory.txt")):
        a, b = span(fields[0])
        for c in range(a, b + 1):
            syllabic[c] = SYLLABIC.index(fields[1])
    for fields in lines(path("IndicPositionalCategory.txt")):
        a, b = span(fields[0])
        for c in range(a, b + 1):
            positional[c] = POSITIONAL.index(fields[1])
    split = []
    for code in range(INDIC_FIRST, INDIC_LAST + 1):
        text = decomposition.get(code, "")
        if text and not text.startswith("<") and syllabic.get(code) == SYLLABIC.index("Vowel_Dependent"):
            parts = [int(p, 16) for p in text.split()]
            if len(parts) == 2:
                split.append((code, parts[0], parts[1]))

    out = sys.stdout
    out.write("// Written by tools/make-script-tables.py from Unicode 16.0.0's\n")
    out.write("// Character Database. Do not edit: run the tool again.\n\n")
    out.write("#![allow(clippy::unreadable_literal)]\n\n")

    def table(name, kind, rows, fmt):
        out.write(f"pub static {name}: &[{kind}] = &[\n")
        for row in rows:
            out.write("    " + fmt(row) + ",\n")
        out.write("];\n\n")

    out.write("/// (first, last, class): BIDI_CLASSES' index; a character in no range is L.\n")
    table("BIDI", "(u32, u32, u8)", bidi_ranges, lambda r: f"(0x{r[0]:X}, 0x{r[1]:X}, {r[2]})")
    out.write("/// (first, last, kind): bits 0-1 the cells (0, 1, 2), bit 2 set if it\n/// extends the cluster before it. A character in no range is one cell.\n")
    table("KINDS", "(u32, u32, u8)", kind_ranges, lambda r: f"(0x{r[0]:X}, 0x{r[1]:X}, {r[2]})")
    out.write("/// (first, last, joining type): 1 R, 2 D, 3 C, 4 L, 5 T; none is U.\n")
    table("JOINING", "(u32, u32, u8)", joining_ranges, lambda r: f"(0x{r[0]:X}, 0x{r[1]:X}, {r[2]})")
    out.write("/// (letter, [isolated, final, initial, medial]): 0 where it has none.\n")
    table("FORMS", "(u32, [u16; 4])", sorted(forms.items()),
          lambda r: f"(0x{r[0]:X}, [0x{r[1][0]:X}, 0x{r[1][1]:X}, 0x{r[1][2]:X}, 0x{r[1][3]:X}])")
    out.write("/// (alef, form: 0 isolated or 1 final, ligature).\n")
    table("LAM_ALEF", "(u32, u8, u32)", sorted(lam_alef), lambda r: f"(0x{r[0]:X}, {r[1]}, 0x{r[2]:X})")
    table("MIRROR", "(u32, u32)", sorted(mirror), lambda r: f"(0x{r[0]:X}, 0x{r[1]:X})")
    out.write("/// (bracket, its pair, 1 if it opens).\n")
    table("BRACKETS", "(u32, u32, u8)", sorted(brackets), lambda r: f"(0x{r[0]:X}, 0x{r[1]:X}, {r[2]})")
    out.write(f"pub const INDIC_FIRST: u32 = 0x{INDIC_FIRST:X};\npub const INDIC_LAST: u32 = 0x{INDIC_LAST:X};\n\n")
    out.write("/// From INDIC_FIRST to INDIC_LAST: (syllabic, positional) category, each\n/// an index of SYLLABIC and POSITIONAL in lib.rs.\n")
    out.write(f"pub static INDIC: [(u8, u8); {INDIC_LAST - INDIC_FIRST + 1}] = [\n")
    for code in range(INDIC_FIRST, INDIC_LAST + 1):
        out.write(f"    ({syllabic.get(code, 0)}, {positional.get(code, 0)}),\n")
    out.write("];\n\n")
    out.write("/// (vowel sign, its first part, its second): the split vowel signs.\n")
    table("INDIC_SPLIT", "(u32, u32, u32)", split, lambda r: f"(0x{r[0]:X}, 0x{r[1]:X}, 0x{r[2]:X})")

    # Patterns (edit-9): category, script, two properties.
    category_ranges = ranges({c: CATEGORIES.index(v) for c, v in category.items()}, 0)
    script = {}
    names = set()
    for fields in lines(path("Scripts.txt")):
        a, b = span(fields[0])
        names.add(fields[1])
        for c in range(a, b + 1):
            script[c] = fields[1]
    script_names = ["Unknown"] + sorted(names)
    script_ranges = ranges({c: script_names.index(v) for c, v in script.items()}, 0)
    white, other_alphabetic = {}, {}
    for fields in lines(path("PropList.txt")):
        a, b = span(fields[0])
        into = {"White_Space": white, "Other_Alphabetic": other_alphabetic}.get(fields[1])
        if into is not None:
            for c in range(a, b + 1):
                into[c] = 1
    alphabetic = {c: 1 for c, v in category.items() if v in ("Lu", "Ll", "Lt", "Lm", "Lo", "Nl")}
    alphabetic.update(other_alphabetic)
    out.write("/// The general categories: CATEGORY's values. A character in no range is Cn.\n")
    out.write("pub static CATEGORIES: [&str; %d] = [%s];\n\n" % (len(CATEGORIES), ", ".join(f'"{n}"' for n in CATEGORIES)))
    out.write("/// (first, last, category): an index of CATEGORIES.\n")
    table("CATEGORY", "(u32, u32, u8)", category_ranges, lambda r: f"(0x{r[0]:X}, 0x{r[1]:X}, {r[2]})")
    out.write("/// The scripts (Scripts.txt's names): SCRIPT's values. In no range is Unknown.\n")
    out.write("pub static SCRIPT_NAMES: [&str; %d] = [\n" % len(script_names))
    for name in script_names:
        out.write(f'    "{name}",\n')
    out.write("];\n\n")
    out.write("/// (first, last, script): an index of SCRIPT_NAMES.\n")
    table("SCRIPT", "(u32, u32, u8)", script_ranges, lambda r: f"(0x{r[0]:X}, 0x{r[1]:X}, {r[2]})")
    out.write("/// (first, last): White_Space.\n")
    table("WHITE_SPACE", "(u32, u32)", ranges(white, 0), lambda r: f"(0x{r[0]:X}, 0x{r[1]:X})")
    out.write("/// (first, last): Alphabetic.\n")
    table("ALPHABETIC", "(u32, u32)", ranges(alphabetic, 0), lambda r: f"(0x{r[0]:X}, 0x{r[1]:X})")


if __name__ == "__main__":
    main()
