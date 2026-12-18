"""Recover ISO/IEC 14496-3's AAC Huffman codebooks (tables 4.A.2-4.A.13)
from PacketVideo's packed tables, and print them as aac/src/tables.rs's
BOOK1-BOOK11 and SCALEFACTOR: (codeword, length) by the standard's index.

Usage: python3 -I aac/tools/aac-books.py hcbtables_binary.cpp

The input is Android's former AAC decoder's `hcbtables_binary.cpp`
(PacketVideo, Apache-2.0), for example from
https://android.googlesource.com/platform/frameworks/av/+/refs/tags/android-4.1.1_r1/media/libstagefright/codecs/aacdec/hcbtables_binary.cpp
(add ?format=TEXT and base64-decode). Its tables are packed for a
partitioned look-up; BOOKS below copies that look-up's partitions from
its decode_huff_cw_binary.cpp. The script runs the look-up on every
input of a book's longest length, reads back each index's codeword and
length, and keeps a book only if it has every index once, is
prefix-free and complete (Kraft sum exactly 1). Only the standard's
numbers come out; no code of that decoder is used by the aac crate.
"""
import re, sys
from fractions import Fraction

src = open(sys.argv[1]).read()
arrays = {}
for name, body in re.findall(r'const\s+U?Int32\s+(huff_tab\w+)\[\d+\]\s*=\s*\{(.*?)\};', src, re.S):
    arrays[name] = [int(v, 16) for v in re.findall(r'0x[0-9a-fA-F]+', body)]

# Per book: (table, longest length, (zero-test shift, its length, its index) or None,
# [(shift, limit, subtract, offset)...], the last (subtract, offset)), copied from
# decode_huff_cw_binary.cpp.
BOOKS = {
    1: ('huff_tab1', 11, (10, 1, 40), [(6, 23, 16, 0), (4, 119, 96, 8), (2, 503, 480, 32)], (2016, 56)),
    2: ('huff_tab2', 9, (6, 3, 40), [(3, 49, 8, 0), (2, 114, 100, 42), (1, 248, 230, 57)], (498, 76)),
    3: ('huff_tab3', 16, (15, 1, 0), [(10, 57, 32, 0), (7, 500, 464, 26), (6, 1016, 1002, 63), (4, 4092, 4068, 78)], (65488, 103)),
    4: ('huff_tab4', 12, None, [(7, 25, 0, 0), (4, 246, 208, 26), (2, 1017, 988, 65)], (4072, 95)),
    5: ('huff_tab5', 13, (12, 1, 40), [(8, 27, 16, 0), (5, 243, 224, 12), (3, 1011, 976, 32), (2, 2041, 2024, 68)], (8168, 86)),
    6: ('huff_tab6', 11, None, [(7, 8, 0, 0), (4, 116, 72, 9), (2, 506, 468, 54)], (2028, 93)),
    7: ('huff_tab7', 12, (11, 1, 0), [(6, 55, 32, 0), (4, 243, 224, 24), (2, 1018, 976, 44)], (4076, 87)),
    8: ('huff_tab8', 10, None, [(5, 20, 0, 0), (3, 117, 84, 21), (2, 250, 236, 55)], (1004, 70)),
    9: ('huff_tab9', 15, None, [(11, 12, 0, 0), (8, 114, 104, 13), (6, 486, 460, 24), (5, 993, 974, 51), (4, 2018, 1988, 71), (3, 4075, 4038, 102), (2, 8183, 8152, 140)], (32736, 172)),
    10: ('huff_tab10', 12, None, [(6, 41, 0, 0), (5, 100, 84, 42), (4, 226, 202, 59), (3, 484, 454, 84), (2, 1010, 970, 115), (1, 2043, 2022, 156)], (4088, 178)),
    11: ('huff_tab11', 12, None, [(6, 26, 0, 0), (5, 69, 54, 27), (4, 198, 140, 43), (3, 452, 398, 102), (2, 1000, 906, 157), (1, 2044, 2002, 252)], (4090, 295)),
    12: ('huff_tab_scl', 19, (18, 1, 60), [(13, 59, 32, 0), (10, 505, 480, 28), (7, 4089, 4048, 54), (5, 16377, 16360, 96), (3, 65526, 65512, 114), (1, 262120, 262108, 129)], (524242, 142)),
}
SIZES = {1: 81, 2: 81, 3: 81, 4: 81, 5: 81, 6: 81, 7: 64, 8: 64, 9: 169, 10: 169, 11: 289, 12: 121}

def decode(book, cw):
    table, longest, zero, parts, last = BOOKS[book]
    if zero and (cw >> zero[0]) == 0:
        return zero[2], zero[1]
    for shift, limit, sub, off in parts:
        if (cw >> shift) <= limit:
            entry = arrays[table][(cw >> shift) - sub + off]
            break
    else:
        entry = arrays[table][cw - last[0] + last[1]]
    return entry >> 16, entry & 0xFFFF

out = []
for book in range(1, 13):
    longest = BOOKS[book][1]
    codes = {}
    for cw in range(1 << longest):
        index, length = decode(book, cw)
        assert 1 <= length <= longest, (book, cw, length)
        code = cw >> (longest - length)
        if index in codes:
            assert codes[index] == (code, length), (book, index, codes[index], (code, length))
        codes[index] = (code, length)
    assert sorted(codes) == list(range(SIZES[book])), (book, len(codes))
    assert sum(Fraction(1, 2 ** l) for _, l in codes.values()) == 1, book
    pairs = sorted((l, c) for c, l in codes.values())
    for i, (l1, c1) in enumerate(pairs):
        for l2, c2 in pairs[i + 1:]:
            assert (c2 >> (l2 - l1)) != c1 or l1 == l2 and c1 != c2, (book, c1, l1, c2, l2)
    assert len(set(pairs)) == len(pairs)
    name = 'SCALEFACTOR' if book == 12 else f'BOOK{book}'
    rows = ', '.join(f'(0x{c:x}, {l})' for c, l in (codes[i] for i in range(SIZES[book])))
    out.append(f'pub const {name}: [(u32, u8); {SIZES[book]}] = [{rows}];')
    print(f'book {book}: {SIZES[book]} codes, longest {max(l for _, l in codes.values())}, complete', file=sys.stderr)
print('\n'.join(out))
