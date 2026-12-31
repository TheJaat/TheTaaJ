#!/usr/bin/env python3
"""make-samples.py - the sample pictures, music and film of the run disk's
/Samples (desktop-basics-1), made here, never downloaded: so that a
machine just installed has something for its picture viewer, its players
and its wallpaper to show.

    tools/make-samples.py OUT_DIR

Writes OUT_DIR/Pictures/{hills,dusk,taaj}.png and mosaic.jpg,
OUT_DIR/Music/{chimes,steps}.wav and OUT_DIR/Videos/bounce.avi - under
5 MB in all (checked). Every pixel, sample and frame is computed - no
time, no randomness but a fixed seed - so what they show and play is the
same on every host. The PNGs' compressed bytes are what the host's zlib
makes of those pixels: another zlib may pack them differently (the
pictures the same); the WAVs, the AVI and the JPEG are written byte by
byte here, the same everywhere.

The pictures are PNGs (zlib, each row filtered "Up" so a smooth sky
packs small) at 1920x1080 and 512x512; the JPEG is the DC-only kind
tools/make-test-avi.py writes - 8x8 blocks of one colour each, so it is
called a mosaic. The music is 16-bit mono PCM at 22050 Hz, plain sine
partials with soft attacks; the film is Motion JPEG frames with PCM sound
in an AVI, as `video` plays.

Only Python's standard library: nothing to install.
"""
import importlib.util
import math
import os
import random
import struct
import sys
import wave
import zlib

HERE = os.path.dirname(os.path.abspath(__file__))
LIMIT = 5 * 1024 * 1024


def avi_writer():
    spec = importlib.util.spec_from_file_location("make_test_avi", os.path.join(HERE, "make-test-avi.py"))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def png(path, width, height, row_of):
    """A truecolour PNG whose row y is row_of(y): bytes, 3 a pixel."""
    raw = bytearray()
    previous = bytes(width * 3)
    for y in range(height):
        row = row_of(y)
        assert len(row) == width * 3
        raw.append(2)  # "Up": the difference from the row above
        raw += bytes((a - b) & 0xFF for a, b in zip(row, previous))
        previous = row

    def chunk(kind, body):
        return struct.pack(">I", len(body)) + kind + body + struct.pack(">I", zlib.crc32(kind + body) & 0xFFFFFFFF)

    data = b"\x89PNG\r\n\x1a\n"
    data += chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0))
    data += chunk(b"IDAT", zlib.compress(bytes(raw), 9))
    data += chunk(b"IEND", b"")
    with open(path, "wb") as f:
        f.write(data)


def mix(a, b, t):
    return tuple(round(x + (y - x) * t) for x, y in zip(a, b))


def clamp(t):
    return 0.0 if t < 0 else 1.0 if t > 1 else t


def hills(width, height):
    """Green hills under a morning sky, a pale sun - three ridges, each
    nearer one darker; the colours steps of a few levels so rows repeat."""
    sky_top, sky_low = (70, 130, 200), (200, 225, 240)
    sun = (width * 0.72, height * 0.28, height * 0.07)
    ridges = [
        (0.55, 0.06, (120, 165, 120), 2.1, 0.3),
        (0.66, 0.07, (80, 140, 80), 3.3, 1.7),
        (0.80, 0.08, (45, 105, 55), 1.6, 4.0),
    ]
    tops = [[height * (base + amp * math.sin(x / width * math.pi * freq + phase) * math.sin(x / width * 2.3 + phase))
             for x in range(width)] for base, amp, _, freq, phase in ridges]

    def row(y):
        out = bytearray()
        sky = mix(sky_top, sky_low, clamp(y / (height * 0.6)))
        for x in range(width):
            colour = sky
            d = math.hypot(x - sun[0], y - sun[1])
            if d < sun[2]:
                colour = (255, 244, 214)
            elif d < sun[2] * 2.2:
                colour = mix((255, 244, 214), sky, clamp((d - sun[2]) / (sun[2] * 1.2)))
            for (_, _, green, _, _), top in zip(ridges, tops):
                if y >= top[x]:
                    shade = clamp((y - top[x]) / (height * 0.5))
                    colour = mix(green, (20, 60, 30), shade * 0.6)
            out += bytes(colour)
        return bytes(out)

    return row


def dusk(width, height, seed=7):
    """Dusk over water: violet to orange, a low sun, its road on the sea,
    a few stars in the dark top."""
    rng = random.Random(seed)
    stars = {(rng.randrange(width), rng.randrange(int(height * 0.35))) for _ in range(140)}
    horizon = int(height * 0.68)
    sun_x, sun_r = width * 0.4, height * 0.09

    def sky_at(y):
        t = y / horizon
        if t < 0.5:
            return mix((28, 20, 60), (120, 60, 120), t / 0.5)
        return mix((120, 60, 120), (250, 150, 80), (t - 0.5) / 0.5)

    def row(y):
        out = bytearray()
        if y < horizon:
            sky = sky_at(y)
            for x in range(width):
                colour = sky
                d = math.hypot(x - sun_x, y - horizon)
                if d < sun_r:
                    colour = (255, 210, 120)
                elif (x, y) in stars:
                    colour = (230, 230, 255)
                out += bytes(colour)
        else:
            depth = (y - horizon) / (height - horizon)
            sea = mix((90, 50, 90), (20, 20, 50), depth)
            # The sun's road: wider and fainter towards the shore, broken
            # into bands.
            half = sun_r * (0.6 + 2.5 * depth)
            band = (y // 6) % 3 != 0
            for x in range(width):
                if band and abs(x - sun_x) < half * (1 - 0.3 * math.sin(y * 0.21)):
                    out += bytes(mix((255, 190, 110), sea, depth * 0.7))
                else:
                    out += bytes(sea)
        return bytes(out)

    return row


def taaj(size):
    """TheTaaJ's mark: a dome on a plinth with its finial, between two
    slim towers, in gold on deep teal - drawn with circles and boxes."""
    bg, gold, shade = (10, 50, 60), (232, 190, 90), (190, 150, 60)
    cx = size / 2
    dome_r = size * 0.2
    dome_cy = size * 0.48
    base_top, base_bottom = size * 0.55, size * 0.78

    def inside(x, y):
        # The plinth and the dome's drum.
        if cx - size * 0.24 <= x <= cx + size * 0.24 and base_top <= y <= base_bottom:
            # Its arch, cut out: a doorway with a round top.
            arch_r, arch_y = size * 0.06, base_bottom - size * 0.13
            if (abs(x - cx) < arch_r and y > arch_y) or math.hypot(x - cx, y - arch_y) < arch_r:
                return None
            return shade if x > cx else gold
        # The dome: a circle, a little onion-pointed at the top.
        dy = y - dome_cy
        if y <= base_top and math.hypot(x - cx, dy) <= dome_r:
            return shade if x > cx else gold
        if dome_cy - dome_r * 1.45 <= y < dome_cy - dome_r * 0.6:
            reach = (y - (dome_cy - dome_r * 1.45)) / (dome_r * 0.85) * dome_r * 0.55
            if abs(x - cx) <= reach:
                return shade if x > cx else gold
        # The finial.
        if abs(x - cx) <= size * 0.008 and dome_cy - dome_r * 1.75 <= y < dome_cy - dome_r * 1.4:
            return gold
        # The towers, each with its cap.
        for tx in (cx - size * 0.36, cx + size * 0.36):
            if abs(x - tx) <= size * 0.025 and size * 0.3 <= y <= base_bottom:
                return gold
            if math.hypot(x - tx, y - size * 0.29) <= size * 0.035 and y <= size * 0.3:
                return gold
        # The ground line.
        if cx - size * 0.42 <= x <= cx + size * 0.42 and base_bottom <= y <= base_bottom + size * 0.02:
            return gold
        return None

    def row(y):
        out = bytearray()
        for x in range(size):
            out += bytes(inside(x + 0.5, y + 0.5) or bg)
        return bytes(out)

    return row


def mosaic_jpeg(avi, path, width=640, height=360):
    """A JPEG of 8x8 blocks: a colour wheel's sweep, for the viewer's
    JPEG path (and `wallpaper`'s)."""

    def colour(bx, by):
        hue = (bx / (width / 8)) * 6
        k = int(hue) % 6
        f = hue - int(hue)
        light = 1 - by / (height / 8) * 0.7
        r, g, b = [(1, f, 0), (1 - f, 1, 0), (0, 1, f), (0, 1 - f, 1), (f, 0, 1), (1, 0, 1 - f)][k]
        return (round(255 * r * light), round(255 * g * light), round(255 * b * light))

    with open(path, "wb") as f:
        f.write(avi.jpeg(width, height, colour))


RATE = 22050


def write_wav(path, samples):
    with wave.open(path, "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(RATE)
        w.writeframes(struct.pack("<%dh" % len(samples), *samples))


def note(frequency, seconds, loud=0.3, bright=0.35):
    """A bell-like note: a soft attack, a long fall, a few partials."""
    n = int(RATE * seconds)
    out = []
    for i in range(n):
        t = i / RATE
        envelope = min(1.0, t / 0.01) * math.exp(-3.0 * t / seconds)
        v = math.sin(2 * math.pi * frequency * t) + bright * math.sin(2 * math.pi * 2 * frequency * t) + bright * 0.4 * math.sin(2 * math.pi * 3.01 * frequency * t)
        out.append(loud * envelope * v / (1 + 1.4 * bright))
    return out


def lay(track, at, piece):
    start = int(at * RATE)
    if len(track) < start + len(piece):
        track.extend([0.0] * (start + len(piece) - len(track)))
    for i, v in enumerate(piece):
        track[start + i] += v


def pcm(track):
    peak = max(1e-9, max(abs(v) for v in track))
    scale = min(1.0, 0.9 / peak)
    return [round(32767 * v * scale) for v in track]


def chimes():
    """Twenty seconds of a pentatonic tune over a slow bass."""
    scale = [261.63, 293.66, 329.63, 392.00, 440.00, 523.25, 587.33, 659.25]
    tune = [0, 2, 4, 5, 4, 2, 3, 1, 0, 2, 4, 7, 6, 4, 5, 3, 2, 4, 1, 0]
    track = []
    for n, step in enumerate(tune):
        lay(track, n * 0.5, note(scale[step], 1.6, 0.3))
    for n, root in enumerate([130.81, 98.00, 110.00, 87.31, 130.81]):
        lay(track, n * 2.0, note(root, 3.0, 0.25, 0.15))
    # The tune again, an octave up and softer, under a held chord.
    for n, step in enumerate(tune):
        lay(track, 10.0 + n * 0.45, note(scale[step] * 2, 1.2, 0.18))
    for f in (261.63, 329.63, 392.00):
        lay(track, 17.5, note(f, 2.5, 0.2, 0.1))
    return pcm(track)


def steps():
    """Eight seconds of a rising and falling arpeggio, for a short test."""
    chord = [220.00, 277.18, 329.63, 440.00, 554.37, 659.25]
    order = chord + chord[-2:0:-1]
    track = []
    for n in range(32):
        lay(track, n * 0.22, note(order[n % len(order)], 0.9, 0.28, 0.5))
    return pcm(track)


def bounce_avi(avi, path, width=320, height=240, fps=12, seconds=6):
    """A ball that falls and bounces, a block high, with a click at each
    bounce and a soft hum: Motion JPEG and PCM, as make-test-avi writes."""
    frames = fps * seconds
    per_frame = RATE // fps
    blocks_wide, blocks_high = width // 8, height // 8
    ground = blocks_high - 3

    def ball_at(n):
        t = n / fps
        period = 1.5
        phase = (t % period) / period
        height_blocks = ground * 0.85 * (1 - (2 * phase - 1) ** 2)
        x = int((n * 0.6) % (blocks_wide - 2))
        return x, int(ground - height_blocks)

    def picture(n):
        bx0, by0 = ball_at(n)

        def colour(bx, by):
            if by >= ground + 2:
                return (60, 120, 60)
            if bx0 <= bx <= bx0 + 1 and by0 <= by <= by0 + 1:
                return (240, 90, 60)
            return mix((40, 70, 140), (150, 190, 230), by / ground)

        return avi.jpeg(width, height, colour)

    def strh(kind, handler, scale, rate_, length, size):
        return avi.chunk(b"strh", kind + handler + struct.pack("<IHHIIIIIIII4h", 0, 0, 0, 0, scale, rate_, 0, length, size, 0xFFFFFFFF, 0, 0, 0, 0, 0))

    video = avi.riff_list(b"strl", [
        strh(b"vids", b"MJPG", 1, fps, frames, 0),
        avi.chunk(b"strf", struct.pack("<IiiHH4sIiiII", 40, width, height, 1, 24, b"MJPG", width * height * 3, 0, 0, 0, 0)),
    ])
    sound = avi.riff_list(b"strl", [
        strh(b"auds", b"\x00\x00\x00\x00", 1, RATE, frames * per_frame, 2),
        avi.chunk(b"strf", struct.pack("<HHIIHH", 1, 1, RATE, RATE * 2, 2, 16)),
    ])
    avih = avi.chunk(b"avih", struct.pack("<IIIIIIIIII4I", 1_000_000 // fps, 0, 0, 0x10, frames, 0, 2, 0, width, height, 0, 0, 0, 0))
    hdrl = avi.riff_list(b"hdrl", [avih, video, sound])
    pieces, index, at = [], [], 4
    period_samples = int(1.5 * RATE)
    for n in range(frames):
        samples = []
        for i in range(per_frame):
            s = n * per_frame + i
            # The ball is on the ground at the start of each period.
            since = s % period_samples
            click = math.exp(-since / 300) * math.sin(2 * math.pi * 900 * since / RATE) if since < 3000 else 0
            hum = 0.15 * math.sin(2 * math.pi * 110 * s / RATE)
            samples.append(round(12000 * (0.7 * click + hum)))
        for name, body in [(b"00dc", picture(n)), (b"01wb", struct.pack("<%dh" % per_frame, *samples))]:
            c = avi.chunk(name, body)
            index.append(name + struct.pack("<III", 0x10, at, len(body)))
            pieces.append(c)
            at += len(c)
    movi = avi.riff_list(b"movi", pieces)
    body = b"AVI " + hdrl + movi + avi.chunk(b"idx1", b"".join(index))
    with open(path, "wb") as f:
        f.write(avi.chunk(b"RIFF", body))


def main():
    if len(sys.argv) != 2:
        print(__doc__.strip().splitlines()[2].strip(), file=sys.stderr)
        return 2
    out = sys.argv[1]
    for part in ("Pictures", "Music", "Videos"):
        os.makedirs(os.path.join(out, part), exist_ok=True)
    avi = avi_writer()
    png(os.path.join(out, "Pictures", "hills.png"), 1920, 1080, hills(1920, 1080))
    png(os.path.join(out, "Pictures", "dusk.png"), 1920, 1080, dusk(1920, 1080))
    png(os.path.join(out, "Pictures", "taaj.png"), 512, 512, taaj(512))
    mosaic_jpeg(avi, os.path.join(out, "Pictures", "mosaic.jpg"))
    write_wav(os.path.join(out, "Music", "chimes.wav"), chimes())
    write_wav(os.path.join(out, "Music", "steps.wav"), steps())
    bounce_avi(avi, os.path.join(out, "Videos", "bounce.avi"))
    total = 0
    for part in ("Pictures", "Music", "Videos"):
        for name in sorted(os.listdir(os.path.join(out, part))):
            size = os.path.getsize(os.path.join(out, part, name))
            total += size
            print("make-samples: %s/%s, %d bytes" % (part, name, size))
    if total > LIMIT:
        print("make-samples: %d bytes in all, more than %d" % (total, LIMIT), file=sys.stderr)
        return 1
    print("make-samples: %d bytes in all" % total)
    return 0


if __name__ == "__main__":
    sys.exit(main())
