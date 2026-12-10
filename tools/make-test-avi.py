#!/usr/bin/env python3
"""make-test-avi.py - a test film for the video player (K236, video-1),
made here, never downloaded: Motion JPEG frames and PCM sound in an AVI.

    tools/make-test-avi.py OUT.avi [--width W] [--height H] [--fps N]
                           [--seconds S] [--no-sound] [--no-index]

Each frame is a dark background with a bright square that moves one
block to the right a frame, and a bar along the top whose length is the
frame's number - so a frame shown can be told from the one before. The
sound is a 440 Hz tone, 16-bit mono at 22050 Hz, one chunk a frame.

The JPEG encoder here is the smallest baseline one there is: every 8x8
block of the pictures is one colour, so each block is its DC value alone
(no AC coefficients, an end-of-block straight after): no DCT to compute,
and every value exact. The frames are still real JPEGs (SOF0, Huffman
tables, YCbCr), which the player decodes as it would any other.

Only Python's standard library: nothing to install.
"""
import argparse
import math
import struct
import sys

BLOCK = 8


def rgb_to_ycbcr(r, g, b):
    y = 0.299 * r + 0.587 * g + 0.114 * b
    cb = 128 - 0.168736 * r - 0.331264 * g + 0.5 * b
    cr = 128 + 0.5 * r - 0.418688 * g - 0.081312 * b
    return [max(0, min(255, round(v))) for v in (y, cb, cr)]


# The standard DC table (ITU T.81 Annex K.3): codes for categories 0-11.
DC_BITS = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0]
DC_VALUES = list(range(12))
# An AC table of one symbol: end-of-block (0x00), code "0".
AC_BITS = [1] + [0] * 15
AC_VALUES = [0x00]


def huffman_codes(bits, values):
    codes, code, k = {}, 0, 0
    for length in range(1, 17):
        for _ in range(bits[length - 1]):
            codes[values[k]] = (code, length)
            code += 1
            k += 1
        code <<= 1
    return codes


DC_CODES = huffman_codes(DC_BITS, DC_VALUES)
AC_CODES = huffman_codes(AC_BITS, AC_VALUES)


class BitWriter:
    def __init__(self):
        self.out = bytearray()
        self.acc = 0
        self.n = 0

    def put(self, value, length):
        for i in range(length - 1, -1, -1):
            self.acc = (self.acc << 1) | ((value >> i) & 1)
            self.n += 1
            if self.n == 8:
                self.out.append(self.acc)
                if self.acc == 0xFF:
                    self.out.append(0x00)  # byte stuffing
                self.acc, self.n = 0, 0

    def flush(self):
        if self.n:
            self.put((1 << (8 - self.n)) - 1, 8 - self.n)  # padded with ones
        return bytes(self.out)


def segment(marker, body):
    return struct.pack(">BBH", 0xFF, marker, len(body) + 2) + body


def jpeg(width, height, block_colour):
    """A baseline JPEG whose 8x8 blocks are block_colour(bx, by) (r, g, b)."""
    out = bytearray(b"\xff\xd8")
    out += segment(0xE0, b"JFIF\x00\x01\x01\x00\x00\x01\x00\x01\x00\x00")
    # One quantization table of ones: the DC value kept exactly.
    out += segment(0xDB, bytes([0x00]) + bytes([1] * 64))
    out += segment(0xC0, struct.pack(">BHHB", 8, height, width, 3) + bytes([1, 0x11, 0, 2, 0x11, 0, 3, 0x11, 0]))
    out += segment(0xC4, bytes([0x00] + DC_BITS + DC_VALUES))
    out += segment(0xC4, bytes([0x10] + AC_BITS + AC_VALUES))
    out += segment(0xDA, bytes([3, 1, 0x00, 2, 0x00, 3, 0x00, 0, 63, 0]))
    bits = BitWriter()
    previous = [0, 0, 0]
    for by in range((height + BLOCK - 1) // BLOCK):
        for bx in range((width + BLOCK - 1) // BLOCK):
            ycc = rgb_to_ycbcr(*block_colour(bx, by))
            for c in range(3):
                # A flat block's DC coefficient is 8 x (value - 128).
                dc = 8 * (ycc[c] - 128)
                diff = dc - previous[c]
                previous[c] = dc
                category = 0 if diff == 0 else abs(diff).bit_length()
                code, length = DC_CODES[category]
                bits.put(code, length)
                if category:
                    bits.put(diff if diff > 0 else diff + (1 << category) - 1, category)
                code, length = AC_CODES[0x00]
                bits.put(code, length)
    out += bits.flush()
    out += b"\xff\xd9"
    return bytes(out)


def chunk(name, body):
    data = name + struct.pack("<I", len(body)) + body
    return data + (b"\x00" if len(body) % 2 else b"")


def riff_list(kind, parts):
    return chunk(b"LIST", kind + b"".join(parts))


def frame_picture(n, width, height):
    blocks_wide = (width + BLOCK - 1) // BLOCK
    blocks_high = (height + BLOCK - 1) // BLOCK
    square = n % max(1, blocks_wide - 1)
    middle = blocks_high // 2

    def colour(bx, by):
        if by == 0 and bx < min(n + 1, blocks_wide):
            return (255, 255, 255)  # the bar: the frame's number
        if by in (middle, middle + 1) and bx in (square, square + 1):
            return (250, 200, 40)  # the square
        return (16, 24, 48)

    return jpeg(width, height, colour)


def main():
    parser = argparse.ArgumentParser(description="Make a Motion JPEG test film.")
    parser.add_argument("out")
    parser.add_argument("--width", type=int, default=160)
    parser.add_argument("--height", type=int, default=120)
    parser.add_argument("--fps", type=int, default=10)
    parser.add_argument("--seconds", type=float, default=3.0)
    parser.add_argument("--no-sound", action="store_true")
    parser.add_argument("--no-index", action="store_true")
    a = parser.parse_args()
    frames = max(1, round(a.fps * a.seconds))
    rate = 22050
    per_frame = rate // a.fps

    def strh(kind, handler, scale, rate_, length, size):
        return chunk(b"strh", kind + handler + struct.pack("<IHHIIIIIIII4h", 0, 0, 0, 0, scale, rate_, 0, length, size, 0xFFFFFFFF, 0, 0, 0, 0, 0))

    video = riff_list(b"strl", [
        strh(b"vids", b"MJPG", 1, a.fps, frames, 0),
        chunk(b"strf", struct.pack("<IiiHH4sIiiII", 40, a.width, a.height, 1, 24, b"MJPG", a.width * a.height * 3, 0, 0, 0, 0)),
    ])
    streams = [video]
    if not a.no_sound:
        streams.append(riff_list(b"strl", [
            strh(b"auds", b"\x00\x00\x00\x00", 1, rate, frames * per_frame, 2),
            chunk(b"strf", struct.pack("<HHIIHH", 1, 1, rate, rate * 2, 2, 16)),
        ]))
    avih = chunk(b"avih", struct.pack("<IIIIIIIIII4I", 1_000_000 // a.fps, 0, 0, 0x10, frames, 0, len(streams), 0, a.width, a.height, 0, 0, 0, 0))
    hdrl = riff_list(b"hdrl", [avih] + streams)

    pieces, index, at = [], [], 4
    for n in range(frames):
        parts = [(b"00dc", frame_picture(n, a.width, a.height))]
        if not a.no_sound:
            samples = [round(12000 * math.sin(2 * math.pi * 440 * (n * per_frame + i) / rate)) for i in range(per_frame)]
            parts.append((b"01wb", struct.pack("<%dh" % per_frame, *samples)))
        for name, body in parts:
            c = chunk(name, body)
            index.append(name + struct.pack("<III", 0x10, at, len(body)))
            pieces.append(c)
            at += len(c)
    movi = riff_list(b"movi", pieces)
    body = b"AVI " + hdrl + movi + (b"" if a.no_index else chunk(b"idx1", b"".join(index)))
    with open(a.out, "wb") as f:
        f.write(chunk(b"RIFF", body))
    print("%s: %d frames of %dx%d at %d a second%s" % (a.out, frames, a.width, a.height, a.fps, "" if a.no_sound else ", 440 Hz sound"))


if __name__ == "__main__":
    sys.exit(main())
