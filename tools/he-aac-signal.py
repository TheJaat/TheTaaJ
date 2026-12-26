#!/usr/bin/env python3
"""he-aac-signal.py: the HE-AAC test vectors' signals and references
(tools/he-aac-vectors.sh, m8-small-1).

  he-aac-signal.py OUT.wav RATE CHANNELS SECONDS
      a test signal: tones, a sweep through SBR's range (6-10 kHz) and a
      little noise; CHANNELS -2 is two channels that are the same.
  he-aac-signal.py --reference DECODED.wav LAG OUT.ref
      every 7th sample pair of a reference decoder's output from our
      sample 4096 on (ours at i + LAG is theirs at i), 3000 at most,
      16-bit little-endian, a mono output's sample given twice.
"""
import math
import random
import struct
import sys
import wave

if sys.argv[1] == "--reference":
    w = wave.open(sys.argv[2])
    ch, n = w.getnchannels(), w.getnframes()
    d = struct.unpack("<%dh" % (n * ch), w.readframes(n))
    lag = int(sys.argv[3])
    out = bytearray()
    j, count = 4096, 0
    while count < 3000 and 0 <= j - lag < n:
        i = j - lag
        left = d[i * ch]
        right = d[i * ch + 1] if ch == 2 else left
        out += struct.pack("<hh", left, right)
        j += 7
        count += 1
    open(sys.argv[4], "wb").write(bytes(out))
    sys.exit(0)

path, rate, ch, secs = sys.argv[1], int(sys.argv[2]), int(sys.argv[3]), float(sys.argv[4])
same = ch == -2
ch = abs(ch)
random.seed(7)
w = wave.open(path, "wb")
w.setnchannels(ch)
w.setsampwidth(2)
w.setframerate(rate)
frames = bytearray()
for i in range(int(rate * secs)):
    t = i / rate
    l = (0.25 * math.sin(2 * math.pi * 440 * t) + 0.12 * math.sin(2 * math.pi * 3000 * t)
         + 0.08 * math.sin(2 * math.pi * (6000 + 4000 * t / secs) * t) + 0.03 * math.sin(2 * math.pi * 11000 * t)
         + 0.02 * (random.random() - 0.5))
    r = (0.22 * math.sin(2 * math.pi * 660 * t + 1) + 0.1 * math.sin(2 * math.pi * 7500 * t)
         + 0.05 * math.sin(2 * math.pi * 9000 * t) * math.sin(2 * math.pi * 2 * t) + 0.02 * (random.random() - 0.5))
    if same:
        r = l
    for v in [l, r][:ch]:
        frames += struct.pack("<h", int(max(-1, min(1, v)) * 32767))
w.writeframes(bytes(frames))
w.close()
