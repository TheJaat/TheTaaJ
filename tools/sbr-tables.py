#!/usr/bin/env python3
"""sbr-tables.py LIBFAAD_DIR: the standard's SBR and PS tables, as Rust.

Writes aac/src/sbr/tables.rs (K238, m8-small-1) to standard output from
faad2's copy of ISO/IEC 14496-3's tables (libfaad/: sbr_qmf_c.h, the QMF
window c, table 4.A.89; sbr_noise.h, the noise table V, 4.A.88;
sbr_huff.c, SBR's ten Huffman books, 4.A.78-4.A.87; ps_syntax.c, PS's
eight, 8.A.18-8.A.25). faad2 keeps the books as binary trees (an entry
>= 0 is the next node, a negative one a leaf: the value plus 64 for
SBR's, plus 31 for PS's); this walks each tree and writes every value's
codeword and length, indexed by value + its offset (the book's largest value, or 0 for
PS's phase books, whose values are 0..7), the
way aac's own books are written (huffman::Book takes them). Only the
numbers are taken: they are the standard's, faad2 is a machine-readable
copy of them. The script refuses a book whose values are not one
contiguous range, each met once, and whose Kraft sum is not exactly 1.
"""
import re
import sys
from fractions import Fraction

src = sys.argv[1]


def read(name):
    with open(f"{src}/{name}") as f:
        return f.read()


def numbers(text):
    return [float(x) for x in re.findall(r"FRAC_CONST\(\s*([-0-9.eE+]+)\s*(?:/\*.*?\*/)?\s*\)", text)]


def tree(text, name):
    m = re.search(r"static const int8_t " + re.escape(name) + r"\[[0-9]*\]\[2\] = \{(.*?)\};", text, re.S)
    if not m:
        sys.exit(f"no table {name}")
    body = re.sub(r"/\*.*?\*/", "", m.group(1), flags=re.S)
    pairs = re.findall(r"\{\s*(-?\d+)\s*,\s*(-?\d+)\s*\}", body)
    return [(int(a), int(b)) for a, b in pairs]


def book(nodes, offset):
    codes = {}

    def walk(at, code, length):
        for bit in (0, 1):
            e = nodes[at][bit]
            c, n = (code << 1) | bit, length + 1
            if e >= 0:
                walk(e, c, n)
            else:
                v = e + offset
                if v in codes:
                    sys.exit(f"value {v} twice")
                codes[v] = (c, n)

    walk(0, 0, 0)
    # faad2 keeps the balance books' values doubled (its delta shift
    # done in the table): halved back to the standard's.
    if all(v % 2 == 0 for v in codes):
        codes = {v // 2: c for v, c in codes.items()}
    lo, hi = min(codes), max(codes)
    if lo not in (-hi, 0) or sorted(codes) != list(range(lo, hi + 1)):
        sys.exit(f"values not -{hi}..{hi} or 0..{hi}")
    if sum(Fraction(1, 2 ** n) for _, n in codes.values()) != 1:
        sys.exit("not complete")
    return -lo, hi, [codes[v] for v in range(lo, hi + 1)]


out = []
w = out.append
w("//! The standard's SBR and PS tables (ISO/IEC 14496-3): the QMF banks'")
w("//! window c (4.A.89), the noise table V (4.A.88), and the Huffman books")
w("//! of SBR's envelopes and noise floors (4.A.78-4.A.87) and of PS's")
w("//! parameters (8.A.18-8.A.25).")
w("//!")
w("//! Written by `tools/sbr-tables.py` from faad2's copy of them (libfaad:")
w("//! sbr_qmf_c.h, sbr_noise.h, sbr_huff.c, ps_syntax.c), not typed. Each")
w("//! book is (codeword, length) by value + `*_OFFSET`, as")
w("//! `huffman::Book` takes them; the script refused any book that was not")
w("//! one contiguous range of values with a Kraft sum of exactly 1, and the")
w("//! tests make every book into a `Book` (which checks again).")
w("")
w("#![allow(clippy::unreadable_literal, clippy::excessive_precision)]")
w("")

c = numbers(read("sbr_qmf_c.h"))
if len(c) != 640:
    sys.exit(f"qmf_c has {len(c)}")
w("/// The QMF window c[0..640] (4.A.89).")
w("pub static QMF_C: [f32; 640] = [")
for i in range(0, 640, 4):
    w("    " + " ".join(f"{v!r}," for v in c[i:i + 4]))
w("];")
w("")

v = numbers(read("sbr_noise.h"))
if len(v) != 1024:
    sys.exit(f"V has {len(v)}")
w("/// The noise table V[0..512] (4.A.88): (real, imaginary).")
w("pub static NOISE: [(f32, f32); 512] = [")
for i in range(0, 1024, 4):
    w(f"    ({v[i]!r}, {v[i + 1]!r}), ({v[i + 2]!r}, {v[i + 3]!r}),")
w("];")
w("")

huff = read("sbr_huff.c")
for name in [
    "t_huffman_env_1_5dB", "f_huffman_env_1_5dB", "t_huffman_env_bal_1_5dB", "f_huffman_env_bal_1_5dB",
    "t_huffman_env_3_0dB", "f_huffman_env_3_0dB", "t_huffman_env_bal_3_0dB", "f_huffman_env_bal_3_0dB",
    "t_huffman_noise_3_0dB", "t_huffman_noise_bal_3_0dB",
]:
    off, lav, codes = book(tree(huff, name), 64)
    up = name.upper().replace("HUFFMAN_", "").replace("_5DB", "_5").replace("_0DB", "_0")
    w(f"/// SBR's book `{name}`: values -{lav}..={lav}, by value + {off}.")
    w(f"pub const {up}_OFFSET: i32 = {off};")
    w(f"pub static {up}: [(u32, u8); {len(codes)}] = [")
    for i in range(0, len(codes), 8):
        w("    " + " ".join(f"({c:#x}, {n})," for c, n in codes[i:i + 8]))
    w("];")
    w("")

ps = read("ps_syntax.c")
for name in [
    "f_huff_iid_def", "t_huff_iid_def", "f_huff_iid_fine", "t_huff_iid_fine",
    "f_huff_icc", "t_huff_icc", "f_huff_ipd", "t_huff_ipd", "f_huff_opd", "t_huff_opd",
]:
    off, lav, codes = book(tree(ps, name), 31)
    up = "PS_" + name.upper().replace("HUFF_", "")
    w(f"/// PS's book `{name}`: values {-off}..={lav}, by value + {off}.")
    w(f"pub const {up}_OFFSET: i32 = {off};")
    w(f"pub static {up}: [(u32, u8); {len(codes)}] = [")
    for i in range(0, len(codes), 8):
        w("    " + " ".join(f"({c:#x}, {n})," for c, n in codes[i:i + 8]))
    w("];")
    w("")

print("\n".join(out).rstrip())
