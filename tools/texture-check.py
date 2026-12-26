#!/usr/bin/env python3
"""texture-check.py - windows' memory drawn by the GPU as the CPU draws it
(K229 part 4-5, k229-blend-2; tools/virgl-test.sh).

    usage: texture-check.py CPU.ppm GPU.ppm AREA SEE-THROUGH [EXACT...]

Each a rectangle X,Y,W,H of the screen. CPU.ppm was taken with windows'
memory composed on the CPU (`display bench textures off`), GPU.ppm with
it kept as the GPU's textures and the windows drawn by the GPU driver's
compositor - an opaque window BLITted, a translucent one laid over what
is below it with blending, the shadows and grips over them as shades.

In AREA (glspin's window drawn by softpipe, and the search window, at
247 of 255, over it) the two pictures must be the same: exactly, outside
SEE-THROUGH (the search window's content); there, at most 2 apart a
channel (the GL's rounding of the blend against the display's
`Format::mix`; a window laid over its own picture, or the wrong rows of
a texture, are tens apart). Each EXACT rectangle (the terminal's top
lines) must be exactly the same too. AREA must hold glspin's clear
colour (24, 44, 72) - the window is there - and neither picture any
magenta (a window's stale memory). Exits 0 saying what it found, or 1
with the first thing wrong.
"""
import sys

CLEAR = (24, 44, 72)
MAGENTA = (255, 0, 255)


def fail(what):
    print(f"texture-check: {what}")
    sys.exit(1)


def read_ppm(path):
    try:
        data = open(path, "rb").read()
    except OSError as error:
        fail(f"{path}: {error.strerror}")
    fields = []
    at = 0
    while len(fields) < 4:
        while at < len(data) and data[at:at + 1].isspace():
            at += 1
        if data[at:at + 1] == b"#":
            while at < len(data) and data[at:at + 1] != b"\n":
                at += 1
            continue
        end = at
        while end < len(data) and not data[end:end + 1].isspace():
            end += 1
        fields.append(data[at:end])
        at = end
    if fields[0] != b"P6" or fields[3] != b"255":
        fail(f"{path}: not a binary PPM of 8-bit channels")
    width, height = int(fields[1]), int(fields[2])
    pixels = data[at + 1:at + 1 + width * height * 3]
    if len(pixels) != width * height * 3:
        fail(f"{path}: short")
    return width, height, pixels


def rect(text):
    try:
        x, y, w, h = (int(n) for n in text.split(","))
    except ValueError:
        fail(f"not a rectangle X,Y,W,H: {text}")
    return x, y, w, h


def inside(r, x, y):
    return r[0] <= x < r[0] + r[2] and r[1] <= y < r[1] + r[3]


def main():
    if len(sys.argv) < 5:
        print(__doc__.strip().splitlines()[2].strip())
        sys.exit(2)
    cpu, gpu = read_ppm(sys.argv[1]), read_ppm(sys.argv[2])
    if cpu[:2] != gpu[:2]:
        fail(f"the pictures are {cpu[0]}x{cpu[1]} and {gpu[0]}x{gpu[1]}")
    width, height = cpu[:2]
    area, see_through = rect(sys.argv[3]), rect(sys.argv[4])
    exact = [rect(a) for a in sys.argv[5:]]
    for picture, name in ((cpu, "the CPU's"), (gpu, "the GPU's")):
        p = picture[2]
        for n in range(0, len(p), 3):
            if tuple(p[n:n + 3]) == MAGENTA:
                fail(f"magenta in {name} picture at ({n // 3 % width}, {n // 3 // width}): a window's memory shown")
    clear = 0
    worst_see_through = 0
    apart = 0
    for r in [area] + exact:
        x0, y0 = max(r[0], 0), max(r[1], 0)
        x1, y1 = min(r[0] + r[2], width), min(r[1] + r[3], height)
        for y in range(y0, y1):
            for x in range(x0, x1):
                at = (y * width + x) * 3
                a, b = cpu[2][at:at + 3], gpu[2][at:at + 3]
                if r is area and tuple(b) == CLEAR:
                    clear += 1
                if a == b:
                    continue
                most = max(abs(a[c] - b[c]) for c in range(3))
                if r is area and inside(see_through, x, y):
                    worst_see_through = max(worst_see_through, most)
                    apart += 1
                    if most > 2:
                        fail(f"({x}, {y}), in the translucent window: the CPU's {tuple(a)}, the GPU's {tuple(b)} - {most} apart")
                    continue
                fail(f"({x}, {y}): the CPU's {tuple(a)}, the GPU's {tuple(b)} - an opaque pixel not the same")
    if clear < 10000:
        fail(f"only {clear} pixels of glspin's clear colour in {sys.argv[3]}: its window is not there")
    print(f"the GPU's picture is the CPU's: every opaque pixel the same ({clear} of glspin's clear colour), "
          f"the translucent window's {apart} pixels apart by at most {worst_see_through}")


main()
