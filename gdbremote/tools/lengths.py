#!/usr/bin/env python3
"""lengths.py BINARY... - x86-64 instructions and their lengths, as
GNU objdump decodes them (llvm-objdump 21 aborted on bash), for gdbremote's length decoder to agree with
(tests/x86-lengths.txt: one instruction's bytes in hex a line).

A sample, not every instruction: each opcode and length is kept a few
times, so that rare encodings are not drowned by common ones. What objdump
cannot decode ("(bad)") is left out.

Run it again only to change the vectors; the test reads the file.
"""

import collections
import os
import re
import subprocess
import sys

OUT = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "tests", "x86-lengths.txt")
LINE = re.compile(r"^\s*[0-9a-f]+:\t((?:[0-9a-f]{2} )+)\s*\t(\S.*)$")


def main():
    if len(sys.argv) < 2:
        sys.exit(__doc__)
    seen = collections.Counter()
    kept = []
    for binary in sys.argv[1:]:
        text = subprocess.run(["objdump", "-d", "-w", "--insn-width=15", binary], capture_output=True, text=True, check=True).stdout
        for line in text.splitlines():
            match = LINE.match(line)
            if not match:
                continue
            raw, assembly = match.group(1).split(), match.group(2)
            if "<unknown>" in assembly or "(bad)" in assembly:
                continue
            mnemonic = assembly.split()[0]
            key = (mnemonic, len(raw), raw[0], raw[1] if len(raw) > 1 else "")
            seen[key] += 1
            if seen[key] <= 3:
                kept.append("".join(raw))
    unique = sorted(set(kept))
    with open(OUT, "w") as out:
        out.write("".join(line + "\n" for line in unique))
    print(f"x86-lengths.txt: {len(unique)} instructions, {len(seen)} kinds")


main()
