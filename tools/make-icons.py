#!/usr/bin/env python3
"""Writes the icons programs draw (K122): 16x16 RGBA PNGs in user/icons/.

They are drawn here, pixel by pixel, so that they are the project's own
and can be made again exactly: run it from the top of the tree. The PNG
is written by hand (zlib and the CRCs from Python's library) - its
numbers big-endian, as PNG says.

  folder.png    a directory (and "..")
  file.png      a file
  picture.png   a PNG or JPEG
"""

import os
import struct
import sys
import zlib

SIZE = 16
CLEAR = (0, 0, 0, 0)


def png(pixels):
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data) & 0xFFFFFFFF)

    raw = b"".join(b"\x00" + bytes(c for p in row for c in p) for row in pixels)
    header = struct.pack(">IIBBBBB", SIZE, SIZE, 8, 6, 0, 0, 0)
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", header) + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b"")


def canvas():
    return [[CLEAR] * SIZE for _ in range(SIZE)]


def box(pixels, x0, y0, x1, y1, colour):
    for y in range(y0, y1 + 1):
        for x in range(x0, x1 + 1):
            pixels[y][x] = colour


def outline(pixels, x0, y0, x1, y1, colour):
    for x in range(x0, x1 + 1):
        pixels[y0][x] = pixels[y1][x] = colour
    for y in range(y0, y1 + 1):
        pixels[y][x0] = pixels[y][x1] = colour


def folder():
    p = canvas()
    edge, body, tab = (150, 100, 20, 255), (240, 190, 70, 255), (220, 165, 50, 255)
    box(p, 1, 2, 6, 4, tab)
    outline(p, 1, 2, 6, 4, edge)
    box(p, 1, 4, 14, 13, body)
    outline(p, 1, 4, 14, 13, edge)
    return p


def file():
    p = canvas()
    edge, body, line = (90, 90, 100, 255), (250, 250, 250, 255), (150, 150, 165, 255)
    box(p, 3, 1, 12, 14, body)
    outline(p, 3, 1, 12, 14, edge)
    # The folded corner.
    for i in range(3):
        for j in range(3 - i):
            p[1 + i][12 - j] = CLEAR
    p[1][9], p[2][10], p[3][11], p[3][10], p[3][9], p[2][9] = edge, edge, edge, edge, edge, edge
    for y in (6, 8, 10, 12):
        box(p, 5, y, 10, y, line)
    return p


def picture():
    p = canvas()
    edge, sky, hill, sun = (60, 70, 90, 255), (120, 180, 235, 255), (70, 150, 70, 255), (250, 220, 60, 255)
    box(p, 1, 2, 14, 13, sky)
    # Two hills, peaks at columns 5 and 11.
    for x in range(2, 14):
        height = max(4 - abs(x - 5), 3 - abs(x - 11), 1)
        box(p, x, 12 - height, x, 12, hill)
    box(p, 10, 4, 12, 6, sun)
    outline(p, 1, 2, 14, 13, edge)
    return p


def main():
    here = os.path.join(os.path.dirname(os.path.abspath(__file__)), "..", "user", "icons")
    for name, draw in (("folder", folder), ("file", file), ("picture", picture)):
        with open(os.path.join(here, name + ".png"), "wb") as out:
            out.write(png(draw()))
    return 0


if __name__ == "__main__":
    sys.exit(main())
