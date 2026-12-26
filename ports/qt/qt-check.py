#!/usr/bin/env python3
"""qt-check.py - qtdemo's window (ports/qt/demo/qtdemo.cpp, qt-1) is on
the screen, drawn by Qt.

    usage: qt-check.py SCREEN.ppm WIDTHxHEIGHT

The window is found by the Fusion style's window colour, (239, 239, 239),
which nothing else on TheTaaJ's desktop is: every pixel of it must lie in
one box no bigger than WIDTHxHEIGHT (the window's content, as qtdemo said
it), and fill much of it - the margins and the space between the field,
the list and the buttons. Inside the box there must be Qt's text: dark
pixels (each channel under 96) where the rows' names, the placeholder and
the buttons' words are, and the list's white base. Exits 0 with what it
found, or 1 with the first thing wrong.
"""
import sys

WINDOW = (239, 239, 239)


def fail(what):
    print(f"qt-check: {what}")
    sys.exit(1)


def read_ppm(path):
    with open(path, "rb") as f:
        data = f.read()
    fields = []
    at = 0
    while len(fields) < 4:
        while data[at:at + 1].isspace():
            at += 1
        if data[at:at + 1] == b"#":
            while data[at:at + 1] not in (b"\n", b""):
                at += 1
            continue
        start = at
        while not data[at:at + 1].isspace():
            at += 1
        fields.append(data[start:at])
    if fields[0] != b"P6" or int(fields[3]) != 255:
        fail(f"{path} is not a P6 picture of 8-bit channels")
    width, height = int(fields[1]), int(fields[2])
    pixels = data[at + 1:at + 1 + width * height * 3]
    if len(pixels) != width * height * 3:
        fail(f"{path} is cut short")
    return width, height, pixels


def main():
    if len(sys.argv) != 3:
        fail("usage: qt-check.py SCREEN.ppm WIDTHxHEIGHT")
    width, height, pixels = read_ppm(sys.argv[1])
    try:
        w, h = (int(side) for side in sys.argv[2].split("x"))
    except ValueError:
        fail(f"not a size: {sys.argv[2]}")
    left, top, right, bottom = width, height, -1, -1
    count = 0
    for y in range(height):
        row = pixels[y * width * 3:(y + 1) * width * 3]
        x = row.find(bytes(WINDOW))
        while x != -1:
            if x % 3 == 0:
                px = x // 3
                count += 1
                left, right = min(left, px), max(right, px)
                top, bottom = min(top, y), max(bottom, y)
            x = row.find(bytes(WINDOW), x + 1)
    if count == 0:
        fail("no pixel of Qt's window colour (239, 239, 239) on the screen")
    box_w, box_h = right - left + 1, bottom - top + 1
    if box_w > w or box_h > h:
        fail(f"Qt's window colour spreads over {box_w}x{box_h} at ({left}, {top}), more than the window's {w}x{h}")
    if count < w * h // 10:
        fail(f"only {count} pixels of Qt's window colour: the window is not drawn")
    dark = white = 0
    for y in range(top, bottom + 1):
        for x in range(left, right + 1):
            i = (y * width + x) * 3
            r, g, b = pixels[i], pixels[i + 1], pixels[i + 2]
            if r < 96 and g < 96 and b < 96:
                dark += 1
            elif r == g == b == 255:
                white += 1
    if dark < 200:
        fail(f"only {dark} dark pixels in the window: no text drawn")
    if white < w * h // 10:
        fail(f"only {white} white pixels in the window: no list drawn")
    print(f"qt-check: qtdemo's window at ({left}, {top}), {box_w}x{box_h} of Qt's window colour "
          f"({count} pixels), {dark} pixels of text, {white} of the list's base")


if __name__ == "__main__":
    main()
