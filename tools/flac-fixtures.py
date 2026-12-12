#!/usr/bin/env python3
"""flac-fixtures.py DIR: the FLAC decoder's test files (K238), made by
the reference encoder - libFLAC, through libsndfile - so that `flac/`'s
host tests check our decoder against files it did not write itself.

Each NAME.flac comes with NAME.pcm: its samples as the encoder was
given them, little-endian i32, interleaved - what decoding must give
back, sample for sample (FLAC is lossless). The signals are chosen to
reach every kind of subframe the encoder writes: silence (CONSTANT),
noise (VERBATIM, or LPC with large residuals), tones and chirps (FIXED
and LPC of high order), stereo that is nearly mono (mid/side and
left/side), and the block sizes and sample sizes a file may have.

The files are committed (flac/testdata); this script is how they were
made, run on MaK-WSL (Ubuntu 26.04's libsndfile 1.2 and libFLAC 1.4),
and how to make them again on a host that has libsndfile.
"""
import ctypes
import math
import os
import random
import struct
import sys

sf = ctypes.CDLL("libsndfile.so.1")


class Info(ctypes.Structure):
    _fields_ = [("frames", ctypes.c_int64), ("samplerate", ctypes.c_int), ("channels", ctypes.c_int),
                ("format", ctypes.c_int), ("sections", ctypes.c_int), ("seekable", ctypes.c_int)]


FLAC, PCM_S8, PCM_16, PCM_24 = 0x170000, 0x0001, 0x0002, 0x0003
WRITE, SET_COMPRESSION_LEVEL = 0x20, 0x1301
sf.sf_open.restype = ctypes.c_void_p
sf.sf_open.argtypes = [ctypes.c_char_p, ctypes.c_int, ctypes.POINTER(Info)]
sf.sf_writef_int.argtypes = [ctypes.c_void_p, ctypes.POINTER(ctypes.c_int), ctypes.c_int64]
sf.sf_command.argtypes = [ctypes.c_void_p, ctypes.c_int, ctypes.c_void_p, ctypes.c_int]
sf.sf_close.argtypes = [ctypes.c_void_p]


def write(path, rate, bits, channels, frames, level=0.5):
    """frames: a list of tuples, each a sample per channel, in `bits`."""
    kind = {8: PCM_S8, 16: PCM_16, 24: PCM_24}[bits]
    info = Info(0, rate, channels, FLAC | kind, 0, 0)
    handle = sf.sf_open(path.encode(), WRITE, ctypes.byref(info))
    if not handle:
        sys.exit(f"flac-fixtures: libsndfile cannot write {path}: {sf.sf_strerror(None)}")
    quality = ctypes.c_double(level)
    sf.sf_command(handle, SET_COMPRESSION_LEVEL, ctypes.byref(quality), ctypes.sizeof(quality))
    # libsndfile's ints are full scale (32 bits): a sample of `bits` is
    # shifted to the top.
    flat = [s << (32 - bits) for frame in frames for s in frame]
    buffer = (ctypes.c_int * len(flat))(*flat)
    if sf.sf_writef_int(handle, buffer, len(frames)) != len(frames):
        sys.exit(f"flac-fixtures: short write to {path}")
    sf.sf_close(handle)
    with open(path[:-5] + ".pcm", "wb") as out:
        out.write(struct.pack(f"<{len(flat)}i", *[s >> (32 - bits) for s in flat]))


def clamp(x, bits):
    top = (1 << (bits - 1)) - 1
    return max(-top - 1, min(top, int(x)))


def main():
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    rnd = random.Random(237238)
    n = 9000
    # 16-bit stereo: a chord in one channel, the same a little delayed
    # and quieter in the other (mid/side), a burst of noise in the middle.
    tone = lambda t, f: math.sin(2 * math.pi * f * t / 44100)
    frames = []
    for t in range(n):
        left = 9000 * tone(t, 440) + 5000 * tone(t, 660) + (rnd.randint(-12000, 12000) if 4000 <= t < 4600 else 0)
        right = 0.8 * left + 300 * tone(t, 3000)
        frames.append((clamp(left, 16), clamp(right, 16)))
    write(f"{out}/stereo16.flac", 44100, 16, 2, frames, 0.6)
    # The same at the fastest setting (FIXED predictors, small blocks)
    # and the best (LPC of high order).
    write(f"{out}/stereo16-fast.flac", 44100, 16, 2, frames, 0.0)
    write(f"{out}/stereo16-best.flac", 44100, 16, 2, frames, 1.0)
    # 24-bit stereo at 48 kHz: a chirp, the right channel independent.
    frames = [(clamp(3_000_000 * math.sin(2 * math.pi * (100 + t / 4) * t / 48000), 24),
               clamp(rnd.randint(-2_000_000, 2_000_000) if t % 997 < 30 else -1_500_000 * math.sin(t / 50), 24)) for t in range(n)]
    write(f"{out}/stereo24.flac", 48000, 24, 2, frames, 0.6)
    # 8-bit mono at 8 kHz: silence for two blocks of 4096 (a CONSTANT
    # subframe; libsndfile asks for blocks of 4096), then a square
    # wave, then white noise (VERBATIM).
    frames = [(0,) for _ in range(8192)] + [((60 if (t // 9) % 2 else -60),) for t in range(3000)] + \
             [(rnd.randint(-128, 127),) for _ in range(3000)]
    write(f"{out}/mono8.flac", 8000, 8, 1, frames, 0.6)
    # The audio boot test's (audio-test.sh): 300 ms of a square wave, a
    # half period of 36 samples (612.5 Hz), 24 bits at a quarter of full
    # volume (8192 when made 16 bits), stereo at 44.1 kHz - so the
    # driver's bytes are exact: 13230 frames, 52920 bytes.
    frames = [((v, v)) for v in ((1 << 21) if (t // 36) % 2 == 0 else -(1 << 21) for t in range(13230))]
    write(f"{out}/tone24.flac", 44100, 24, 2, frames, 0.6)
    # 16-bit mono at 22.05 kHz, 7 frames only: a file shorter than a block.
    write(f"{out}/short16.flac", 22050, 16, 1, [(v,) for v in (0, 1, -1, 32767, -32768, 1234, -4321)], 0.6)


main()
