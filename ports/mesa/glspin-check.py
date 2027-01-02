#!/usr/bin/env python3
"""glspin-check.py - glspin's frame (ports/mesa/glspin.c, mesa-3) is on
the screen.

    usage: glspin-check.py SCREEN.ppm WIDTHxHEIGHT [HASH]
           glspin-check.py hash PICTURE.ppm
           glspin-check.py compare SOFT.ppm GPU.ppm WIDTHxHEIGHT
           glspin-check.py near SCREEN.ppm OTHER.ppm WIDTHxHEIGHT LEVELS PIXELS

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
bottom-right GRIPxGRIP must match softpipe's to 2 a channel: the
display draws its resize grip there, on the CPU over softpipe's frame,
on the GPU over the texture (k229-blend-1: before it the GPU's picture
covered the grip, and the square was left out).

`shadow PICTURE.ppm` (k229-blend-1): a smaller window above a GPU one -
its shadow, drawn by the GPU over the GPU's picture, must be on the
screen exactly as the CPU draws one (gui::compose::shadow_alpha): along
at least 60 rows, the seven pixels before glspin's clear colour are the
clear colour mixed towards black by 96, 96, 96, 92, 80, 61 and 34 of 255
(to 2 a channel), or by the unfocused window's 64, 64, 64, 61, 53, 40
and 23 (look-1). And no magenta anywhere. `shadow SOFT.ppm PICTURE.ppm`
also checks the GPU window's rows below the smaller one and its shadow
against softpipe's window in SOFT (no row more than 2 pixels apart by
more than 8): the terminal under them printed while they were up, and
the GPU redrew the window there in pieces of a line or two (k229-blend-1's
Bugs 5: each piece read rows of the picture too high or too low).

`covered PICTURE.ppm` (k229-blend-1): the system's own screen (the
lock's) is up over a GPU window drawing frames: not one pixel of
glspin's clear colour, nor of magenta, may be on the screen.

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
    worst = inside = grip = 0
    for y in range(height):
        for x in range(width):
            a, b = at(soft, sl + x, st + y), at(gpu, gl + x, gt + y)
            if x >= width - GRIP and y >= height - GRIP:
                # The grip: the display's lines on the clear colour (the
                # cube is far from the corner), on the GPU's picture as
                # on the CPU's (k229-blend-1).
                if b == MAGENTA:
                    magenta += 1
                if max(abs(p - q) for p, q in zip(a, b)) > 2:
                    grip += 1
                continue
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
            f"the rest by at most {inside}; {magenta} magenta; the grip's lines {grip} apart")
    if grip:
        fail(f"{said} - the grip is not drawn over the GPU's picture as over softpipe's")
    if magenta:
        fail(f"{said} - the window's memory is on the screen, not its GPU texture")
    if inside > 8:
        fail(f"{said} - off the edges more than 8 apart")
    if edges > width * height // 100:
        fail(f"{said} - more than 1% apart on edges")
    print(said)


def mixed(channel, alpha):
    """A channel mixed towards black by alpha of 255, as gfx's mix."""
    return (channel * (255 - alpha) + 127) // 255


SHADOW = (96, 96, 96, 92, 80, 61, 34)
# A window's shadow without the focus (look-1: gui::compose::
# SHADOW_UNFOCUSED, two thirds as dark). Either is looked for: which of
# the two windows has the focus is the test's, not this check's.
SHADOW_UNFOCUSED = (64, 64, 64, 61, 53, 40, 23)


def shadow(path, soft_path=None):
    screen = read_ppm(path)
    width, height, pixels = screen
    if MAGENTA in [pixels[i:i + 3] for i in range(0, width * height * 3, 3)]:
        fail(f"{path}: magenta on the screen - a GPU window's memory shown")
    wants = [[bytes(mixed(c, a) for c in CLEAR) for a in profile] for profile in (SHADOW, SHADOW_UNFOCUSED)]
    near = lambda got, want: all(max(abs(p - q) for p, q in zip(g, w)) <= 2 for g, w in zip(got, want))
    rows = []
    for y in range(height):
        row = pixels[y * width * 3:(y + 1) * width * 3]
        for x in range(len(SHADOW), width):
            if row[x * 3:x * 3 + 3] != CLEAR:
                continue
            got = [row[(x - len(SHADOW) + n) * 3:(x - len(SHADOW) + n) * 3 + 3] for n in range(len(SHADOW))]
            if any(near(got, want) for want in wants):
                rows.append((x - len(SHADOW), y))
                break
    if len(rows) < 60:
        fail(f"{path}: a window's shadow over glspin's clear colour on {len(rows)} rows, not 60 or more")
    columns = sorted({x for x, _ in rows})
    print(f"a shadow over the GPU's window as the CPU draws it, on {len(rows)} rows (from column {columns[0]}"
          f"{'' if len(columns) == 1 else f' to {columns[-1]}'}, rows {rows[0][1]} to {rows[-1][1]}); no magenta")
    if soft_path:
        # Where the smaller window's shadow ends below it: the same seven
        # pixels down a column, then the clear colour.
        ends = [y + len(SHADOW) for x in range(width) for y in range(height - len(SHADOW))
                if pixels[((y + len(SHADOW)) * width + x) * 3:((y + len(SHADOW)) * width + x) * 3 + 3] == CLEAR
                and any(near([pixels[((y + n) * width + x) * 3:((y + n) * width + x) * 3 + 3] for n in range(len(SHADOW))], want)
                        for want in wants)]
        if not ends:
            fail(f"{path}: no shadow below the smaller window")
        below(screen, read_ppm(soft_path), max(ends))


def below(gpu, soft, first):
    """The GPU window's rows from screen row `first` down - past the
    smaller window and its shadow, redrawn in pieces as the terminal
    under it printed - as softpipe's (k229-blend-1's Bugs 5: each piece
    read rows of its own height too high or too low)."""
    sl, st, sw, sh, _ = clear_box(soft)
    gl, gt, _, _, _ = clear_box(gpu)

    def at(screen, x, y):
        i = (y * screen[0] + x) * 3
        return screen[2][i:i + 3]

    wrong = []
    for y in range(max(first - gt, 0), sh - GRIP):
        apart = 0
        for x in range(sw):
            a, b = at(soft, sl + x, st + y), at(gpu, gl + x, gt + y)
            if max(abs(p - q) for p, q in zip(a, b)) > 8:
                apart += 1
        # The edges' few pixels (compare's rule: virgl and softpipe
        # differ on a cube's edge), not a row of another.
        if apart > 2:
            wrong.append(y)
    looked = sh - GRIP - max(first - gt, 0)
    if looked < 100:
        fail(f"only {looked} rows of the GPU window below the shadow to look at")
    if wrong:
        fail(f"the GPU window below the smaller one: {len(wrong)} of {looked} rows not softpipe's (window rows {wrong[0]} to {wrong[-1]})")
    print(f"the GPU window below it, redrawn in pieces: its {looked} rows as softpipe's")


def covered(path):
    width, height, pixels = read_ppm(path)
    seen = [pixels[i:i + 3] for i in range(0, width * height * 3, 3)]
    clear, magenta = seen.count(CLEAR), seen.count(MAGENTA)
    if clear or magenta:
        fail(f"{path}: {clear} pixels of glspin's clear colour and {magenta} of magenta under the system's screen")
    print(f"the system's screen covers everything: no pixel of glspin's ({width}x{height} looked at)")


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
    if len(sys.argv) == 3 and sys.argv[1] in ("shadow", "covered"):
        (shadow if sys.argv[1] == "shadow" else covered)(sys.argv[2])
        return
    if len(sys.argv) == 4 and sys.argv[1] == "shadow":
        shadow(sys.argv[3], sys.argv[2])
        return
    if len(sys.argv) == 5 and sys.argv[1] == "compare":
        compare(sys.argv[2], sys.argv[3], sys.argv[4])
        return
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
