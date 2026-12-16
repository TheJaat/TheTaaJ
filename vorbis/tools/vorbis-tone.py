#!/usr/bin/env python3
"""vorbis-tone.py OUT: half a second of one tone as an Ogg Vorbis file
(k238-3), for audio-test.sh's step after the Opus one.

660 Hz, a sine at a quarter of full scale, mono, 48 kHz (the mixer's
rate: nothing resampled, so the driver's bytes are exact - 24000 frames,
96000 bytes of the mixer's 16-bit stereo), quality 0.5. Encoded by
libvorbisenc with vorbis-fixtures.py's `encode` (the same ctypes
binding), whose last page's granule trims the stream to exactly 24000
samples. The file is committed (vorbis/testdata/tone660.ogg); run again
with the same libvorbis, the same bytes.
"""
import importlib.util
import math
import os
import sys

here = os.path.dirname(os.path.abspath(__file__))
spec = importlib.util.spec_from_file_location("vorbis_fixtures", os.path.join(here, "vorbis-fixtures.py"))
fixtures = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fixtures)

RATE = 48000
FRAMES = RATE // 2
FREQUENCY = 660

tone = [0.25 * math.sin(2 * math.pi * FREQUENCY * n / RATE) for n in range(FRAMES)]
data = fixtures.encode([tone], RATE, 0.5, 0x54414A56)
rate, channels, pcm = fixtures.reference_decode(data)
assert (rate, channels) == (RATE, 1)
assert len(pcm) == FRAMES, len(pcm)
with open(sys.argv[1], "wb") as f:
    f.write(data)
print(f"{sys.argv[1]}: {len(data)} bytes, {FRAMES} samples of {FREQUENCY} Hz at {RATE} Hz (libvorbis decodes {len(pcm)})")
