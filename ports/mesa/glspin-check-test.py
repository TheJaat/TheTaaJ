#!/usr/bin/env python3
"""glspin-check-test.py - host checks of glspin-check.py's `near`
(k230-llvmpipe-1), the comparison llvmpipe-test.sh makes of two
drivers' first frames.

    usage: python3 ports/mesa/glspin-check-test.py [GLSPIN_CHECK]

Each case makes two screens, each with a 64x48 box of glspin's clear
colour (the second elsewhere on its screen), changes some pixels, and
checks the exit status and the counts said. GLSPIN_CHECK is the script
checked (default: the one beside this file - another for a mutant).
Prints "ok"/"FAIL" a case; exits 1 if any failed."""
import os
import subprocess
import sys
import tempfile

CHECK = sys.argv[1] if len(sys.argv) > 1 else os.path.join(os.path.dirname(os.path.abspath(__file__)), "glspin-check.py")
WORK = tempfile.mkdtemp(prefix="glspin-check-test.")
CLEAR = (24, 44, 72)
W, H = 200, 120
BW, BH = 64, 48


def screen(path, left, top, changes=()):
    px = [[(200, 200, 200)] * W for _ in range(H)]
    for y in range(BH):
        for x in range(BW):
            px[top + y][left + x] = CLEAR
    # a "cube" in the middle, not the clear colour
    for y in range(16, 32):
        for x in range(24, 40):
            px[top + y][left + x] = (180, 20, 20)
    for (x, y, rgb) in changes:
        px[top + y][left + x] = rgb
    with open(path, "wb") as f:
        f.write(b"P6\n%d %d\n255\n" % (W, H))
        f.write(bytes(c for row in px for p in row for c in p))


def run(a, b, levels, allowed):
    r = subprocess.run([sys.executable, "-I", CHECK, "near", a, b, f"{BW}x{BH}", str(levels), str(allowed)],
                       capture_output=True, text=True)
    return r.returncode, r.stdout.strip()


fails = 0


def expect(name, got, code, text):
    global fails
    ok = got[0] == code and text in got[1]
    print(("ok   " if ok else "FAIL ") + name + ": " + repr(got))
    fails += not ok


A, B = f"{WORK}/a.ppm", f"{WORK}/b.ppm"
screen(A, 10, 10)
screen(B, 100, 50)
expect("same picture, box elsewhere", run(A, B, 16, 0), 0, "0 of 3072 pixels differ, by 0 levels at most; 0 by more than 16")
screen(B, 100, 50, [(30, 20, (190, 20, 20)), (31, 20, (180, 36, 20))])
expect("two pixels within 16", run(A, B, 16, 0), 0, "2 of 3072 pixels differ, by 16 levels at most; 0 by more than 16")
screen(B, 100, 50, [(30, 20, (197, 20, 20)), (31, 20, (180, 36, 20))])
expect("one pixel 17 apart, none allowed", run(A, B, 16, 0), 1, "1 by more than 16 - more than 0")
expect("one pixel 17 apart, one allowed", run(A, B, 16, 1), 0, "1 by more than 16")
# the grip square (bottom-right 12x12) is left out: a change there counts not
screen(B, 100, 50, [(BW - 1, BH - 1, (180, 20, 20)), (BW - 12, BH - 12, (180, 20, 20))])
expect("grip left out", run(A, B, 16, 0), 0, "0 of 3072 pixels differ")
screen(B, 100, 50, [(BW - 13, BH - 1, (90, 90, 90))])
expect("next to the grip counts", run(A, B, 16, 0), 1, "1 by more than 16")
# a box of another size is refused
screen(B, 100, 50, [(BW - 1, y, (1, 2, 3)) for y in range(BH)])
expect("box of another size", run(A, B, 16, 0), 1, "not 64x48")
for name in ("a.ppm", "b.ppm"):
    os.remove(os.path.join(WORK, name))
os.rmdir(WORK)
sys.exit(1 if fails else 0)
