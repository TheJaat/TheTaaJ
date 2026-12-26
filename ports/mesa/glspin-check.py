#!/usr/bin/env python3
"""glspin-check.py - glspin's frame (ports/mesa/glspin.c, mesa-3) is on
the screen.

    usage: glspin-check.py SCREEN.ppm WIDTHxHEIGHT [HASH]
           glspin-check.py hash PICTURE.ppm
           glspin-check.py near SCREEN.ppm OTHER.ppm WIDTHxHEIGHT LEVELS PIXELS

The window is found by glspin's clear colour (24, 44, 72), which nothing
else on the desktop is: every pixel of it on the screen must lie in one
box of WIDTHxHEIGHT - the window's content, the cube in its middle and
the clear colour all round it. With HASH, the box's pixels must be the
first frame exactly (the host's, or AArch64's own: mesa-test.sh): their FNV-1a hash (RGB, row by row) with the
bottom-right GRIPxGRIP left out - the display draws its resize grip
there (gui/src/desktop.rs) - is HASH.

`near` (k230-llvmpipe-1) compares two drivers' first frames, each found
on its screen as above: llvmpipe's and softpipe's are both GL's picture
of the cube, but their arithmetic differs (llvmpipe's vectors of
floats, softpipe's own), so not to the bit - at most PIXELS pixels of
the box (the grip left out) may differ by more than LEVELS in a colour,
and it says how many differ at all and by how much at most.

`hash PICTURE.ppm` says that hash of a picture: of the host's first
frame (build/mesa/host/glspin.ppm, written by `make mesa-host`) it is
the HASH mesa-test.sh gives. Exits 0 with what it found, or 1 with the
first thing wrong.
"""
import sys

CLEAR = bytes((24, 44, 72))
GRIP = 12


def fail(what):
    print(f"glspin-check: {what}")
    sys.exit(1)


def read_ppm(path):
    """Width, height and the RGB bytes of a binary PPM."""
    try:
        with open(path, "rb") as f:
            data = f.read()
    except OSError as error:
        fail(f"cannot read {path}: {error.strerror}")
    fields, pos = [], 0
    while len(fields) < 4:
        while data[pos:pos + 1].isspace():
            pos += 1
        if data[pos:pos + 1] == b"#":
            while data[pos:pos + 1] not in (b"\n", b""):
                pos += 1
            continue
        start = pos
        while pos < len(data) and not data[pos:pos + 1].isspace():
            pos += 1
        fields.append(data[start:pos])
    if fields[0] != b"P6" or fields[3] != b"255":
        fail(f"{path} is not a binary PPM with 255 levels")
    width, height = int(fields[1]), int(fields[2])
    pixels = data[pos + 1:]
    if len(pixels) < width * height * 3:
        fail(f"{path} is cut short")
    return width, height, pixels


def frame_hash(screen, left, top, width, height):
    """FNV-1a of the box's RGB rows, its bottom-right GRIP square
    left out."""
    w, _, pixels = screen
    value = 0xcbf29ce484222325
    for y in range(top, top + height):
        right = width - GRIP if y >= top + height - GRIP else width
        start = (y * w + left) * 3
        for byte in pixels[start:start + right * 3]:
            value ^= byte
            value = (value * 0x100000001b3) & 0xFFFFFFFFFFFFFFFF
    return value


def clear_box(screen):
    """The bounds of every pixel of the clear colour, and their count."""
    width, height, pixels = screen
    xs, ys, count = [], [], 0
    for y in range(height):
        row = pixels[y * width * 3:(y + 1) * width * 3]
        at = row.find(CLEAR)
        first = None
        last = None
        while at != -1:
            if at % 3 == 0:
                count += 1
                if first is None:
                    first = at // 3
                last = at // 3
            at = row.find(CLEAR, at + 1)
        if first is not None:
            xs += [first, last]
            ys.append(y)
    if count == 0:
        fail("no pixel of glspin's clear colour on the screen")
    return min(xs), min(ys), max(xs) - min(xs) + 1, max(ys) - min(ys) + 1, count


def near(first, second, want, levels, pixels_allowed):
    """How far apart the two screens' boxes of the clear colour are."""
    boxes = []
    for screen in (first, second):
        left, top, width, height, _ = clear_box(screen)
        if (width, height) != want:
            fail(f"the clear colour spans {width}x{height} at ({left}, {top}), not {want[0]}x{want[1]}")
        boxes.append((left, top))
    width, height = want
    differ = beyond = most = 0
    for y in range(height):
        right = width - GRIP if y >= height - GRIP else width
        rows = []
        for (left, top), screen in zip(boxes, (first, second)):
            start = ((top + y) * screen[0] + left) * 3
            rows.append(screen[2][start:start + right * 3])
        if rows[0] == rows[1]:
            continue
        for x in range(right):
            a, b = rows[0][x * 3:x * 3 + 3], rows[1][x * 3:x * 3 + 3]
            if a != b:
                apart = max(abs(p - q) for p, q in zip(a, b))
                differ += 1
                most = max(most, apart)
                if apart > levels:
                    beyond += 1
    found = (f"{differ} of {width * height} pixels differ, by {most} levels at most; "
             f"{beyond} by more than {levels}")
    if beyond > pixels_allowed:
        fail(f"{found} - more than {pixels_allowed}")
    print(found)


def main():
    if len(sys.argv) == 7 and sys.argv[1] == "near":
        near(read_ppm(sys.argv[2]), read_ppm(sys.argv[3]), tuple(int(n) for n in sys.argv[4].split("x")),
             int(sys.argv[5]), int(sys.argv[6]))
        return
    if len(sys.argv) == 3 and sys.argv[1] == "hash":
        picture = read_ppm(sys.argv[2])
        print(f"{frame_hash(picture, 0, 0, picture[0], picture[1]):016x}")
        return
    if len(sys.argv) not in (3, 4):
        fail("usage: glspin-check.py SCREEN.ppm WIDTHxHEIGHT [HASH]")
    screen = read_ppm(sys.argv[1])
    want = tuple(int(n) for n in sys.argv[2].split("x"))
    left, top, width, height, count = clear_box(screen)
    if (width, height) != want:
        fail(f"the clear colour spans {width}x{height} at ({left}, {top}), not {want[0]}x{want[1]}")
    found = f"glspin's {width}x{height} at ({left}, {top}), {count} pixels of its clear colour"
    if len(sys.argv) == 4:
        value = frame_hash(screen, left, top, width, height)
        if value != int(sys.argv[3], 16):
            fail(f"{found}, but its pixels' hash is {value:016x}, not the first frame's {sys.argv[3]}")
        found += f", its pixels the first frame's (hash {value:016x})"
    print(found)


main()
