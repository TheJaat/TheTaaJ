#!/usr/bin/env python3
"""full-fold.py: Unicode's full case folding's longer mappings, as Rust.

Writes the FULL_FOLD table of console/src/lib.rs (K274, small-term-1) to
standard output: every character whose full case folding (CaseFolding.txt's
F mappings, as Python's str.casefold gives them) is two or three
characters - "ß" as "ss", "ﬁ" as "fi", "İ" as "i" and a dot above. The
characters that fold to one are left to console::fold (the C and S
mappings). Run with the Python whose unicodedata.unidata_version is the
Unicode the table should follow; the table says which.
"""

import sys
import unicodedata


def main():
    rows = []
    for cp in range(0x110000):
        if 0xD800 <= cp < 0xE000:
            continue
        folded = chr(cp).casefold()
        if len(folded) > 1:
            if len(folded) > 3:
                sys.exit(f"U+{cp:04X} folds to {len(folded)} characters: the table holds 3")
            rows.append((cp, folded))
    out = sys.stdout
    out.write(f"/// CaseFolding.txt's F mappings (Unicode {unicodedata.unidata_version}, as Python's str.casefold):\n")
    out.write("/// a character and the two or three it folds to, sorted. Written by\n")
    out.write("/// tools/full-fold.py.\n")
    out.write(f"const FULL_FOLD: [(char, [char; 3]); {len(rows)}] = [\n")
    for cp, folded in rows:
        parts = [f"'\\u{{{ord(c):X}}}'" for c in folded] + ["'\\0'"] * (3 - len(folded))
        out.write(f"    ('\\u{{{cp:X}}}', [{', '.join(parts)}]),\n")
    out.write("];\n")


if __name__ == "__main__":
    main()
