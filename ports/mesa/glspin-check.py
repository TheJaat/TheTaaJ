#!/usr/bin/env python3
"""glspin-check.py - glspin's frame (ports/mesa/glspin.c, mesa-3) is on
the screen.

    usage: glspin-check.py SCREEN.ppm WIDTHxHEIGHT [HASH]
           glspin-check.py hash PICTURE.ppm
           glspin-check.py compare SOFT.ppm GPU.ppm WIDTHxHEIGHT

The window is found by glspin's clear colour (24, 44, 72), which nothing
else on the desktop is: every pixel of it on the screen must lie in one
box of WIDTHxHEIGHT - the window's content, the cube in its middle and
the clear colour all round it. With HASH, the box's pixels must be the
first frame exactly (the host's, or AArch64's own: mesa-test.sh): their FNV-1a hash (RGB, row by row) with the
bottom-right GRIPxGRIP left out - the display draws its resize grip
there (gui/src/desktop.rs) - is HASH.

`compare SOFT.ppm GPU.ppm WIDTHxHEIGHT` (K229, k229-compose-1): the
window composed on the host's GPU (GPU.ppm: glspin drawn with virgl,
its texture blitted into the screen by the GPU driver's compositor)
against the same first frame drawn by softpipe and composed on the CPU
(SOFT.ppm). Each window is found by its clear colour; the GPU's must
have no pixel of magenta (glspin --mark-memory fills the window's own
memory with it once the display composes from the texture: a magenta
pixel is the memory shown by mistake), and its pixels may differ from
softpipe's only as two GLs may (virgl-1's bug 7): off the cube's edges
by at most 8 a channel, on edges (a pixel with a 4-neighbour more than
32 away in softpipe's picture) in at most 1% of the pixels. The
bottom-right GRIPxGRIP is left out: the display draws its grip there,
and on the GPU the window's picture goes over it.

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


MAGENTA = bytes((255, 0, 255))


def compare(soft_path, gpu_path, size):
    soft, gpu = read_ppm(soft_path), read_ppm(gpu_path)
    want = tuple(int(n) for n in size.split("x"))
    boxes = []
    for name, screen in (("softpipe's", soft), ("the GPU's", gpu)):
        left, top, width, height, _ = clear_box(screen)
        if (width, height) != want:
            fail(f"{name} clear colour spans {width}x{height} at ({left}, {top}), not {want[0]}x{want[1]}")
        boxes.append((left, top))
    (sl, st), (gl, gt) = boxes
    width, height = want

    def at(screen, x, y):
        w = screen[0]
        i = (y * w + x) * 3
        return screen[2][i:i + 3]

    magenta = differ = edges = 0
    worst = inside = 0
    for y in range(height):
        for x in range(width):
            if x >= width - GRIP and y >= height - GRIP:
                continue
            a, b = at(soft, sl + x, st + y), at(gpu, gl + x, gt + y)
            if b == MAGENTA:
                magenta += 1
            if a == b:
                continue
            differ += 1
            by = max(abs(p - q) for p, q in zip(a, b))
            worst = max(worst, by)
            edge = any(
                0 <= x + dx < width and 0 <= y + dy < height
                and max(abs(p - q) for p, q in zip(a, at(soft, sl + x + dx, st + y + dy))) > 32
                for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)))
            if edge:
                edges += 1
            else:
                inside = max(inside, by)
    said = (f"the GPU-composed window ({width}x{height} at ({gl}, {gt})) against softpipe's ({sl}, {st}): "
            f"{differ} of {width * height} pixels differ, by at most {worst}; {edges} of them on an edge, "
            f"the rest by at most {inside}; {magenta} magenta")
    if magenta:
        fail(f"{said} - the window's memory is on the screen, not its GPU texture")
    if inside > 8:
        fail(f"{said} - off the edges more than 8 apart")
    if edges > width * height // 100:
        fail(f"{said} - more than 1% apart on edges")
    print(said)


def main():
    if len(sys.argv) == 5 and sys.argv[1] == "compare":
        compare(sys.argv[2], sys.argv[3], sys.argv[4])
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
