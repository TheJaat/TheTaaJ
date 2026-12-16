#!/usr/bin/env python3
"""mp3-fixtures.py DIR: the MP3 decoder's test files (K238), encoded by
LAME (libmp3lame) and decoded for reference by libmpg123, both through
ctypes, so that `mp3/`'s host tests check our decoder against files and
samples it did not make itself.

LAME and libmpg123 are LGPL: they are used here as programs to run, not
as sources; nothing of theirs is in the crate.

Each NAME.mp3 comes with NAME.f32: libmpg123's decoding of it, little-
endian float32, interleaved, with gapless trimming off - every sample of
every audio frame, from the first frame's first sample (libmpg123 skips
the Xing/Info frame, as our decoder does). `manifest.txt` has a line per
file: name, sample rate, channels, the number of samples per channel
given to the encoder, the reference's samples per channel, and where
libmpg123's gapless-trimmed output lies in the untrimmed one (offset and
length; "- -" for a file without a LAME tag, which is not trimmed).

The signals are chosen to reach the decoder's paths: silence; tones;
chirps; noise; clicks (which make the encoder switch to short blocks);
mono, stereo (left/right), joint stereo (mid/side); 32 to 320 kbit/s,
VBR; MPEG-1 (32, 44.1, 48 kHz), MPEG-2 (16, 22.05, 24 kHz) and MPEG-2.5
(8, 11.025, 12 kHz); with and without an ID3v2 tag and a Xing/Info tag;
CRC-protected frames. LAME writes neither intensity stereo nor mixed
blocks, so three files are LAME's with bits of the side information
changed where the change keeps the bitstream decodable: the intensity
flag of joint-stereo frames set (MPEG-1, and MPEG-2 frames whose right
channel's scalefactors take the same bits either way) and the mixed-block
flag of short-block granules whose first scalefactors are 0 bits long
(so every later bit stays where it was) - libmpg123 decodes those too.

Run with `python3 -I tools/mp3-fixtures.py testdata` on a host that has
libmp3lame.so.0 and libmpg123.so.0 (made on TheJat-WSL with LAME 3.101
and libmpg123 0.49).
"""
import ctypes
import math
import os
import random
import struct
import sys

lame = ctypes.CDLL("libmp3lame.so.0")
mpg = ctypes.CDLL("libmpg123.so.0")

P = ctypes.c_void_p
lame.lame_init.restype = P
for f in ["lame_set_in_samplerate", "lame_set_out_samplerate", "lame_set_num_channels", "lame_set_mode",
          "lame_set_brate", "lame_set_VBR", "lame_set_quality", "lame_set_bWriteVbrTag", "lame_set_force_short_blocks",
          "lame_set_error_protection", "lame_set_allow_diff_short", "lame_init_params", "lame_close"]:
    getattr(lame, f).argtypes = [P] + ([ctypes.c_int] if f not in ("lame_init_params", "lame_close") else [])
lame.lame_set_VBR_quality.argtypes = [P, ctypes.c_float]
FP = ctypes.POINTER(ctypes.c_float)
BP = ctypes.POINTER(ctypes.c_ubyte)
lame.lame_encode_buffer_ieee_float.argtypes = [P, FP, FP, ctypes.c_int, BP, ctypes.c_int]
lame.lame_encode_flush.argtypes = [P, BP, ctypes.c_int]
lame.lame_get_lametag_frame.argtypes = [P, BP, ctypes.c_size_t]
lame.lame_get_lametag_frame.restype = ctypes.c_size_t

mpg.mpg123_new.restype = P
mpg.mpg123_new.argtypes = [ctypes.c_char_p, ctypes.POINTER(ctypes.c_int)]
mpg.mpg123_param.argtypes = [P, ctypes.c_int, ctypes.c_long, ctypes.c_double]
mpg.mpg123_format_none.argtypes = [P]
mpg.mpg123_format.argtypes = [P, ctypes.c_long, ctypes.c_int, ctypes.c_int]
mpg.mpg123_open.argtypes = [P, ctypes.c_char_p]
mpg.mpg123_getformat.argtypes = [P, ctypes.POINTER(ctypes.c_long), ctypes.POINTER(ctypes.c_int), ctypes.POINTER(ctypes.c_int)]
mpg.mpg123_read.argtypes = [P, ctypes.c_void_p, ctypes.c_size_t, ctypes.POINTER(ctypes.c_size_t)]
mpg.mpg123_close.argtypes = [P]
mpg.mpg123_delete.argtypes = [P]

STEREO, JOINT, MONO = 0, 1, 3
ADD_FLAGS, REMOVE_FLAGS = 2, 13
F_QUIET, F_GAPLESS = 0x20, 0x40
ENC_FLOAT_32 = 0x200
DONE, NEW_FORMAT = -12, -11
RATES = [8000, 11025, 12000, 16000, 22050, 24000, 32000, 44100, 48000]


def encode(left, right, rate, mode, brate=None, vbr=None, tag=True, short=False, crc=False):
    """Samples (floats in -1..1; right None for mono) to MP3 bytes."""
    g = lame.lame_init()
    ch = 1 if right is None else 2
    lame.lame_set_in_samplerate(g, rate)
    lame.lame_set_out_samplerate(g, rate)
    lame.lame_set_num_channels(g, ch)
    lame.lame_set_mode(g, mode)
    lame.lame_set_quality(g, 2)
    if vbr is None:
        lame.lame_set_VBR(g, 0)
        lame.lame_set_brate(g, brate)
    else:
        lame.lame_set_VBR(g, 4)
        lame.lame_set_VBR_quality(g, vbr)
    lame.lame_set_bWriteVbrTag(g, 1 if tag else 0)
    if short:
        lame.lame_set_force_short_blocks(g, 1)
    if crc:
        lame.lame_set_error_protection(g, 1)
    if lame.lame_init_params(g) < 0:
        sys.exit(f"mp3-fixtures: LAME refuses {rate} Hz {mode} {brate} {vbr}")
    n = len(left)
    lb = (ctypes.c_float * n)(*left)
    rb = (ctypes.c_float * n)(*(right if right is not None else left))
    size = n * 2 + 8192
    buf = (ctypes.c_ubyte * size)()
    out = bytearray()
    k = lame.lame_encode_buffer_ieee_float(g, lb, rb, n, buf, size)
    if k < 0:
        sys.exit("mp3-fixtures: LAME failed")
    out += bytes(buf[:k])
    k = lame.lame_encode_flush(g, buf, size)
    out += bytes(buf[:k])
    if tag:
        t = lame.lame_get_lametag_frame(g, buf, size)
        out[:t] = bytes(buf[:t])
    lame.lame_close(g)
    return bytes(out)


def reference(path, gapless):
    """libmpg123's decoding: (rate, channels, interleaved floats)."""
    err = ctypes.c_int(0)
    h = mpg.mpg123_new(b"generic", ctypes.byref(err))
    if not h:
        sys.exit("mp3-fixtures: mpg123_new failed")
    mpg.mpg123_param(h, ADD_FLAGS, F_QUIET, 0.0)
    mpg.mpg123_param(h, ADD_FLAGS if gapless else REMOVE_FLAGS, F_GAPLESS, 0.0)
    mpg.mpg123_format_none(h)
    for r in RATES:
        mpg.mpg123_format(h, r, 3, ENC_FLOAT_32)
    if mpg.mpg123_open(h, path.encode()) != 0:
        sys.exit(f"mp3-fixtures: libmpg123 cannot open {path}")
    rate, chans, enc = ctypes.c_long(), ctypes.c_int(), ctypes.c_int()
    buf = (ctypes.c_ubyte * 65536)()
    done = ctypes.c_size_t()
    raw = bytearray()
    while True:
        r = mpg.mpg123_read(h, buf, 65536, ctypes.byref(done))
        raw += bytes(buf[:done.value])
        if r == NEW_FORMAT:
            mpg.mpg123_getformat(h, ctypes.byref(rate), ctypes.byref(chans), ctypes.byref(enc))
            continue
        if r == DONE:
            break
        if r != 0:
            sys.exit(f"mp3-fixtures: libmpg123 error {r} on {path}")
    mpg.mpg123_getformat(h, ctypes.byref(rate), ctypes.byref(chans), ctypes.byref(enc))
    mpg.mpg123_close(h)
    mpg.mpg123_delete(h)
    return rate.value, chans.value, list(struct.unpack(f"<{len(raw) // 4}f", raw))


def id3v2(text):
    """A small ID3v2.3 tag with a title frame."""
    body = b"TIT2" + struct.pack(">I", len(text) + 1) + b"\0\0" + b"\0" + text
    body += b"\0" * 37  # padding
    n = len(body)
    size = bytes([(n >> 21) & 127, (n >> 14) & 127, (n >> 7) & 127, n & 127])
    return b"ID3\x03\x00\x00" + size + body


# --- headers and side information, for the bit-flipped files ---------

def frames(data):
    """(offset, length, header fields) of each frame, walking from the
    first sync (the files here have nothing else between frames)."""
    i = 0
    if data[:3] == b"ID3":
        i = 10 + ((data[6] << 21) | (data[7] << 14) | (data[8] << 7) | data[9])
    out = []
    while i + 4 <= len(data):
        b1, b2, b3 = data[i + 1], data[i + 2], data[i + 3]
        if data[i] != 0xFF or b1 & 0xE0 != 0xE0:
            break
        ver = (b1 >> 3) & 3  # 3 MPEG-1, 2 MPEG-2, 0 MPEG-2.5
        lsf = ver != 3
        rate = [44100, 48000, 32000][(b2 >> 2) & 3] >> {3: 0, 2: 1, 0: 2}[ver]
        br = ([0, 32, 40, 48, 56, 64, 80, 96, 112, 128, 160, 192, 224, 256, 320] if not lsf else
              [0, 8, 16, 24, 32, 40, 48, 56, 64, 80, 96, 112, 128, 144, 160])[b2 >> 4]
        n = (72 if lsf else 144) * br * 1000 // rate + ((b2 >> 1) & 1)
        out.append((i, n, dict(lsf=lsf, mono=(b3 >> 6) == 3, joint=(b3 >> 6) == 1, crc=b1 & 1 == 0)))
        i += n
    return out


class BitField:
    def __init__(self, data, start):
        self.data, self.pos = data, start * 8

    def read(self, n):
        v = 0
        for _ in range(n):
            v = (v << 1) | ((self.data[self.pos >> 3] >> (7 - (self.pos & 7))) & 1)
            self.pos += 1
        return v


def granules(data, off, f):
    """Each granule's side information: list of dicts with bit offsets."""
    b = BitField(data, off + 4 + (2 if f["crc"] else 0))
    nch = 1 if f["mono"] else 2
    if f["lsf"]:
        b.read(8)
        b.read(1 if nch == 1 else 2)
        ngr = 1
    else:
        b.read(9)
        b.read(5 if nch == 1 else 3)
        b.read(4 * nch)
        ngr = 2
    out = []
    for gr in range(ngr):
        for ch in range(nch):
            g = dict(gr=gr, ch=ch)
            g["part23"] = b.read(12)
            b.read(9 + 8)
            g["sfc_pos"] = b.pos
            g["sfc"] = b.read(9 if f["lsf"] else 4)
            g["ws"] = b.read(1)
            if g["ws"]:
                g["block_type"] = b.read(2)
                g["mixed_pos"] = b.pos
                g["mixed"] = b.read(1)
                b.read(10 + 9)
            else:
                g["block_type"] = 0
                b.read(15 + 7)
            if not f["lsf"]:
                b.read(1)
            b.read(2)
            out.append(g)
    return out


SLEN1 = [0, 0, 0, 0, 3, 1, 1, 1, 2, 2, 2, 3, 3, 3, 4, 4]
NR = [[[6, 5, 5, 5], [9, 9, 9, 9], [6, 9, 9, 9]], [[6, 5, 7, 3], [9, 9, 12, 6], [6, 9, 12, 6]],
      [[11, 10, 0, 0], [18, 18, 0, 0], [15, 18, 0, 0]], [[7, 7, 7, 0], [12, 12, 12, 0], [6, 15, 12, 0]],
      [[6, 6, 6, 3], [12, 9, 9, 6], [6, 12, 9, 6]], [[8, 8, 5, 0], [15, 12, 9, 0], [6, 18, 9, 0]]]


def lsf_part2_bits(sfc, intensity, kind):
    if not intensity:
        if sfc < 400:
            slen, row = [(sfc >> 4) // 5, (sfc >> 4) % 5, (sfc & 15) >> 2, sfc & 3], 0
        elif sfc < 500:
            s = sfc - 400
            slen, row = [(s >> 2) // 5, (s >> 2) % 5, s & 3, 0], 1
        else:
            s = sfc - 500
            slen, row = [s // 3, s % 3, 0, 0], 2
    else:
        isc = sfc >> 1
        if isc < 180:
            slen, row = [isc // 36, (isc % 36) // 6, (isc % 36) % 6, 0], 3
        elif isc < 244:
            s = isc - 180
            slen, row = [(s & 63) >> 4, (s & 15) >> 2, s & 3, 0], 4
        else:
            s = isc - 244
            slen, row = [s // 3, s % 3, 0, 0], 5
    return sum(n * s for n, s in zip(NR[row][kind], slen))


def put_bits(data, pos, n, v):
    for i in range(n):
        bit = (v >> (n - 1 - i)) & 1
        p = pos + i
        data[p >> 3] = (data[p >> 3] & ~(0x80 >> (p & 7))) | (bit << (7 - (p & 7)))


def set_intensity(data):
    """Sets the intensity-stereo bit in joint-stereo frames. In MPEG-1
    that changes only the stereo processing. In MPEG-2 the right
    channel's scalefactors are then read another way, so its
    scalefac_compress is changed too, to one whose intensity reading
    takes as many bits as the original reading did: the same bits read
    as other values (intensity positions, odd, even and illegal ones),
    every later bit where it was."""
    data = bytearray(data)
    flipped = 0
    for idx, (off, n, f) in enumerate(frames(data)):
        if not f["joint"] or f["crc"] or idx == 0:  # frame 0: the Info tag
            continue
        if f["lsf"]:
            g = granules(data, off, f)[1]
            kind = 0 if g["block_type"] != 2 else (2 if g["mixed"] else 1)
            want = lsf_part2_bits(g["sfc"], False, kind)
            same = [c for c in range(511, -1, -1) if lsf_part2_bits(c, True, kind) == want]
            if not same:
                continue
            # Vary which one, so that both intensity scales are used.
            put_bits(data, g["sfc_pos"], 9, same[idx % min(len(same), 4)])
        data[off + 3] |= 0x10
        flipped += 1
    return bytes(data), flipped


def set_mixed(data):
    """Sets the mixed-block flag of short-block granules whose first
    group of scalefactors has no bits (MPEG-1)."""
    data = bytearray(data)
    flipped = 0
    for idx, (off, n, f) in enumerate(frames(data)):
        if f["lsf"] or f["crc"] or idx == 0:
            continue
        for g in granules(data, off, f):
            if g["ws"] and g["block_type"] == 2 and not g["mixed"] and SLEN1[g["sfc"]] == 0:
                p = g["mixed_pos"]
                data[p >> 3] |= 0x80 >> (p & 7)
                flipped += 1
    return bytes(data), flipped


# --- signals ----------------------------------------------------------

def tone(n, rate, freqs, amp=0.3, phase=0.0):
    return [sum(amp * math.sin(2 * math.pi * f * t / rate + phase) for f in freqs) for t in range(n)]


def chirp(n, rate, f0, f1, amp=0.4):
    out = []
    for t in range(n):
        x = t / rate
        d = n / rate
        out.append(amp * math.sin(2 * math.pi * (f0 * x + (f1 - f0) * x * x / (2 * d))))
    return out


def noise(n, rnd, amp=0.3):
    return [amp * (rnd.random() * 2 - 1) for _ in range(n)]


def clicks(n, rate, rnd, every=0.06, amp=0.8):
    """Silence and a low hum broken by sharp decaying bursts."""
    out = tone(n, rate, [180], 0.05)
    step = int(every * rate)
    for start in range(step // 3, n, step):
        for k in range(min(int(0.01 * rate), n - start)):
            out[start + k] += amp * math.exp(-k / (0.0015 * rate)) * (rnd.random() * 2 - 1)
    return out


def main():
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    rnd = random.Random(238)
    manifest = []

    def secs(rate, s):
        return int(rate * s)

    def make(name, data, rate, ch, n):
        path = f"{out}/{name}.mp3"
        with open(path, "wb") as fh:
            fh.write(data)
        r, c, raw = reference(path, False)
        r2, c2, gap = reference(path, True)
        if (r, c) != (rate, ch) or (r2, c2) != (rate, ch):
            sys.exit(f"mp3-fixtures: {name}: libmpg123 says {r} Hz {c} ch")
        frames_raw = len(raw) // ch
        # Where the trimmed output sits in the untrimmed one.
        where = "- -"
        if len(gap) != len(raw):
            k = len(gap) // ch
            for off in range(0, frames_raw - k + 1):
                if raw[off * ch:(off + k) * ch] == gap:
                    where = f"{off} {k}"
                    break
            else:
                sys.exit(f"mp3-fixtures: {name}: trimmed output not found in the untrimmed one")
        with open(f"{out}/{name}.f32", "wb") as fh:
            fh.write(struct.pack(f"<{len(raw)}f", *raw))
        manifest.append(f"{name} {rate} {ch} {n} {frames_raw} {where}")
        print(f"{name}: {len(data)} bytes, {frames_raw} samples/ch, gapless {where}")

    # MPEG-1.
    r = 44100
    n = secs(r, 0.25)
    left = [a + b for a, b in zip(tone(n, r, [440, 1250], 0.25), chirp(n, r, 200, 9000, 0.2))]
    right = [a + b for a, b in zip(tone(n, r, [660], 0.3), chirp(n, r, 9000, 300, 0.2))]
    make("j44-128", id3v2(b"joint stereo tones") + encode(left, right, r, JOINT, 128), r, 2, n)

    n = secs(r, 0.2)
    quiet = [0.0] * (n // 2) + tone(n - n // 2, r, [330], 0.1)
    make("m44-32", encode(quiet, None, r, MONO, 32), r, 1, n)

    r = 48000
    n = secs(r, 0.15)
    make("s48-320", encode(noise(n, rnd, 0.5), noise(n, rnd, 0.4), r, STEREO, 320), r, 2, n)

    # Full scale, few lines: the largest values, which only tables 16
    # and 24 with many escape bits hold.
    n = secs(r, 0.1)
    make("s48-320-loud", encode(tone(n, r, [187.5], 0.99), tone(n, r, [1500, 3000], 0.49), r, STEREO, 320), r, 2, n)

    r = 32000
    n = secs(r, 0.3)
    make("j32-vbr", encode(chirp(n, r, 50, 15000), chirp(n, r, 15000, 50, 0.3), r, JOINT, vbr=1.0), r, 2, n)

    r = 44100
    n = secs(r, 0.3)
    c = clicks(n, r, rnd)
    make("j44-192-clicks", encode(c, [0.7 * x for x in c[5:]] + [0.0] * 5, r, JOINT, 192), r, 2, n)

    n = secs(r, 0.2)
    make("j44-noxing", encode(tone(n, r, [523, 784], 0.3), tone(n, r, [523, 1046], 0.3), r, JOINT, 96, tag=False), r, 2, n)

    n = secs(r, 0.15)
    make("s44-crc-short", encode(noise(n, rnd, 0.2), tone(n, r, [2000], 0.3), r, STEREO, 112, short=True, crc=True), r, 2, n)

    # MPEG-2.
    r = 22050
    n = secs(r, 0.3)
    make("j22-64", encode(chirp(n, r, 100, 10000), chirp(n, r, 300, 7000, 0.35), r, JOINT, 64), r, 2, n)

    r = 24000
    n = secs(r, 0.3)
    make("m24-vbr", id3v2(b"mono vbr") + encode(noise(n, rnd, 0.1), None, r, MONO, vbr=4.0), r, 1, n)

    r = 16000
    n = secs(r, 0.4)
    c = clicks(n, r, rnd, 0.08)
    make("j16-32-clicks", encode(c, tone(n, r, [400], 0.2), r, JOINT, 32), r, 2, n)

    # MPEG-2.5.
    r = 11025
    n = secs(r, 0.4)
    make("m11-16", encode([a + b for a, b in zip(tone(n, r, [700], 0.3), noise(n, rnd, 0.05))], None, r, MONO, 16), r, 1, n)

    r = 12000
    n = secs(r, 0.4)
    make("j12-24", encode(chirp(n, r, 100, 5000), tone(n, r, [900], 0.3), r, JOINT, 24), r, 2, n)

    r = 8000
    n = secs(r, 0.5)
    make("m8-8-clicks", encode(clicks(n, r, rnd, 0.1), None, r, MONO, 8), r, 1, n)

    # Intensity stereo and mixed blocks: LAME's bits, changed.
    r = 44100
    n = secs(r, 0.2)
    data = encode(chirp(n, r, 500, 16000), [0.8 * x for x in chirp(n, r, 500, 16000)], r, JOINT, 64)
    data, k = set_intensity(data)
    print(f"is-j44: intensity bit set in {k} frames")
    make("is-j44", data, r, 2, n)

    r = 22050
    n = secs(r, 0.3)
    data = encode(chirp(n, r, 300, 10000), [0.6 * x for x in chirp(n, r, 300, 10000)], r, JOINT, 64)
    data, k = set_intensity(data)
    print(f"is-j22: intensity bit set in {k} frames")
    make("is-j22", data, r, 2, n)

    r = 44100
    n = secs(r, 0.15)
    data = encode(tone(n, r, [150, 3000], 0.2), tone(n, r, [200, 5000], 0.2), r, JOINT, 64, short=True)
    data, k = set_mixed(data)
    print(f"mixed-j44: mixed-block flag set in {k} granules")
    make("mixed-j44", data, r, 2, n)

    with open(f"{out}/manifest.txt", "w") as fh:
        fh.write("# name rate channels input-samples reference-samples gapless-offset gapless-length\n")
        fh.write("\n".join(manifest) + "\n")


if __name__ == "__main__":
    main()
