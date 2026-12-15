#!/usr/bin/env python3
"""mp3-tone.py OUT: half a second of one tone as an MP3 file, an ID3v2
tag before it (k238-3), for audio-test.sh's step after the Vorbis one.

523 Hz, a sine at a quarter of full scale, mono, 48 kHz (the mixer's
rate: nothing resampled), 128 kbit/s CBR. LAME encodes it, through
mp3-fixtures.py's `encode` (the same ctypes binding), with its Info tag
giving the encoder's delay and padding, so a gapless decoder plays
exactly 24000 samples - 96000 bytes of the mixer's 16-bit stereo. The
ID3v2 tag in front is what `play` must step over to find the frames.
libmpg123's own gapless decoding is checked to give the 24000. The
file is committed (mp3/testdata/tone523.mp3).
"""
import importlib.util
import math
import os
import sys
import tempfile

here = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("mp3_fixtures", os.path.join(here, "mp3-fixtures.py"))
fixtures = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixtures)

RATE = 48000
FRAMES = RATE // 2
FREQUENCY = 523
MONO = 3  # LAME's MPEG_mode MONO

tone = [0.25 * math.sin(2 * math.pi * FREQUENCY * n / RATE) for n in range(FRAMES)]
data = fixtures.id3v2(b"TheTaaJ audio-test tone") + fixtures.encode(tone, None, RATE, MONO, brate=128)
with tempfile.TemporaryDirectory() as scratch:
    path = os.path.join(scratch, "tone.mp3")
    with open(path, "wb") as f:
        f.write(data)
    rate, channels, pcm = fixtures.reference(path, True)
assert (rate, channels) == (RATE, 1), (rate, channels)
assert len(pcm) == FRAMES, len(pcm)
with open(sys.argv[1], "wb") as f:
    f.write(data)
print(f"{sys.argv[1]}: {len(data)} bytes, {FRAMES} samples of {FREQUENCY} Hz at {RATE} Hz (libmpg123, gapless, decodes {len(pcm)})")
