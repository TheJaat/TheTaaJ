#!/usr/bin/env python3
"""cpio.py OUT NAME=FILE ... - a newc initramfs (uncompressed) holding the
given files at the root, and the directories /dev, /proc, /sys, /mnt.
For J115's Linux guest (linux-guest.sh); written here because the host
has no cpio."""
import sys


def entry(name, mode, data=b"", ino=[1]):
    ino[0] += 1
    name_bytes = name.encode() + b"\0"
    header = "070701" + "".join(
        "%08x" % value
        for value in (ino[0], mode, 0, 0, 1, 0, len(data), 0, 0, 0, 0, len(name_bytes), 0)
    )
    out = header.encode() + name_bytes
    out += b"\0" * (-len(out) % 4)
    out += data + b"\0" * (-len(data) % 4)
    return out


def main():
    out = bytearray()
    for directory in ("dev", "proc", "sys", "mnt"):
        out += entry(directory, 0o040755)
    for pair in sys.argv[2:]:
        name, path = pair.split("=", 1)
        with open(path, "rb") as f:
            out += entry(name, 0o100755, f.read())
    out += entry("TRAILER!!!", 0)
    out += b"\0" * (-len(out) % 512)
    with open(sys.argv[1], "wb") as f:
        f.write(out)


main()
