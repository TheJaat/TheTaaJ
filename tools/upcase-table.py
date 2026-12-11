#!/usr/bin/env python3
"""upcase-table.py UPCASE OUT - fat/src/upcase.rs, the table FAT's long
names are compared by (TheTaaJ, fat-case-1), from NTFS's default $UpCase.

FAT keeps no up-case table on its disk: Windows' FAT driver compares long
names by the same simple mapping NTFS writes into every volume it makes
- one UTF-16 unit to one, no unit to two (so "ß" stays "ß"). UPCASE is
that table as mkntfs writes it, 65536 units little-endian:

    truncate -s 4M v.img && mkntfs -F -Q -q v.img && ntfscat v.img '$UpCase' > upcase.bin
    python3 tools/upcase-table.py upcase.bin fat/src/upcase.rs

Its 973 changed units are written as runs - (first, count, delta, step):
`count` units from `first`, `step` apart, each mapped `delta` on - 134 of
them, about a kilobyte, instead of the table's 128 KiB."""
import struct
import sys

data = open(sys.argv[1], "rb").read()
if len(data) != 2 * 65536:
    sys.exit(f"upcase-table: {sys.argv[1]} is {len(data)} bytes, not 131072")
up = struct.unpack("<65536H", data)
changed = [(u, up[u] - u) for u in range(65536) if up[u] != u]
runs = []
i = 0
while i < len(changed):
    first, delta = changed[i]
    best = (1, 1)
    for step in (1, 2):
        n = 1
        while i + n < len(changed) and changed[i + n] == (first + n * step, delta):
            n += 1
        if n > best[0]:
            best = (n, step)
    runs.append((first, best[0], delta, best[1]))
    i += best[0]
# The runs must give the table back, unit for unit.
back = list(range(65536))
for first, count, delta, step in runs:
    for n in range(count):
        back[first + n * step] += delta
assert back == list(up), "the runs do not give the table back"

with open(sys.argv[2], "w") as out:
    out.write("""//! The up-case table FAT's long names are compared by (fat-case-1): NTFS's
//! default $UpCase, as mkntfs writes it - the simple mapping Windows' FAT
//! driver uses, one UTF-16 unit to one ("ß" stays itself). Written by
//! tools/upcase-table.py from that table; not to be changed by hand.
//!
//! Runs of (first, count, delta, step): `count` units from `first`, `step`
//! apart, each one's capital `delta` past it.

pub(crate) const RUNS: [(u16, u16, i32, u8); %d] = [
""" % len(runs))
    for first, count, delta, step in runs:
        out.write(f"    (0x{first:04X}, {count}, {delta}, {step}),\n")
    out.write("];\n")
print(f"upcase-table: {len(changed)} units in {len(runs)} runs, the table given back whole")
