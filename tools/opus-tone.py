#!/usr/bin/env python3
"""opus-tone.py OUT: one second of one tone as an Ogg Opus file (k238-2).

audio-test.sh's last step plays it (MaK-WSL's 299: "a one-second
one-tone fixture"). 880 Hz, a sine at a quarter of full scale, mono,
48000 samples. It is encoded by the system's libopus (the reference
encoder, through ctypes) at 64 kbit/s in 20 ms frames, and the Ogg pages
are written here (RFC 3533 and RFC 7845):

- OpusHead gives the encoder's lookahead as the pre-skip, so the first
  sample decoded after it is the tone's first;
- the last page's granule position is pre-skip + 48000, so a player
  that trims at the end (RFC 7845 4.4) plays exactly 48000 samples.

The file is committed (opus/testdata/tone.opus): the test needs no
libopus. Run again, the same libopus gives the same bytes (the stream's
serial number is fixed).
"""
import ctypes
import ctypes.util
import math
import struct
import sys

RATE = 48000
FREQUENCY = 880
SAMPLES = RATE  # one second
FRAME = 960  # 20 ms
SERIAL = 0x54414A21  # "TAJ!"

OPUS_APPLICATION_AUDIO = 2049
OPUS_SET_BITRATE = 4002
OPUS_GET_LOOKAHEAD = 4027


def crc32_ogg(data):
    crc = 0
    for byte in data:
        crc ^= byte << 24
        for _ in range(8):
            crc = ((crc << 1) ^ 0x04C11DB7) & 0xFFFFFFFF if crc & 0x80000000 else (crc << 1) & 0xFFFFFFFF
    return crc


def page(packets, granule, sequence, flags):
    lacing = b""
    for p in packets:
        lacing += b"\xff" * (len(p) // 255) + bytes([len(p) % 255])
    assert len(lacing) <= 255
    header = struct.pack("<4sBBqIII", b"OggS", 0, flags, granule, SERIAL, sequence, 0) + bytes([len(lacing)]) + lacing
    body = b"".join(packets)
    crc = crc32_ogg(header + body)
    return header[:22] + struct.pack("<I", crc) + header[26:] + body


def main():
    name = ctypes.util.find_library("opus")
    if not name:
        sys.exit("opus-tone.py: libopus is not installed")
    lib = ctypes.CDLL(name)
    lib.opus_encoder_create.restype = ctypes.c_void_p
    error = ctypes.c_int()
    encoder = lib.opus_encoder_create(RATE, 1, OPUS_APPLICATION_AUDIO, ctypes.byref(error))
    if error.value != 0:
        sys.exit(f"opus-tone.py: opus_encoder_create: {error.value}")
    encoder = ctypes.c_void_p(encoder)
    lib.opus_encoder_ctl(encoder, OPUS_SET_BITRATE, ctypes.c_int(64000))
    lookahead = ctypes.c_int()
    lib.opus_encoder_ctl(encoder, OPUS_GET_LOOKAHEAD, ctypes.byref(lookahead))
    preskip = lookahead.value

    # The tone, then silence to fill the last frame: the decoder's output
    # is the input delayed by the pre-skip, so pre-skip more samples are
    # encoded than are kept.
    total = -(-(SAMPLES + preskip) // FRAME) * FRAME
    amplitude = 0.25 * 32767
    pcm = [int(round(amplitude * math.sin(2 * math.pi * FREQUENCY * n / RATE))) if n < SAMPLES else 0 for n in range(total)]

    head = b"OpusHead" + struct.pack("<BBHIhB", 1, 1, preskip, RATE, 0, 0)
    vendor = b"TheTaaJ opus-tone.py"
    tags = b"OpusTags" + struct.pack("<I", len(vendor)) + vendor + struct.pack("<I", 0)
    out = page([head], 0, 0, 0x02) + page([tags], 0, 1, 0)

    packets = []
    buffer = (ctypes.c_ubyte * 4000)()
    for start in range(0, total, FRAME):
        frame = (ctypes.c_short * FRAME)(*pcm[start:start + FRAME])
        n = lib.opus_encode(encoder, frame, FRAME, buffer, len(buffer))
        if n < 0:
            sys.exit(f"opus-tone.py: opus_encode: {n}")
        packets.append(bytes(buffer[:n]))
    lib.opus_encoder_destroy(encoder)

    # Ten packets (200 ms) a page; the last page ends the stream, its
    # granule the samples kept.
    sequence = 2
    for first in range(0, len(packets), 10):
        group = packets[first:first + 10]
        last = first + 10 >= len(packets)
        granule = preskip + SAMPLES if last else (first + len(group)) * FRAME
        out += page(group, granule, sequence, 0x04 if last else 0)
        sequence += 1
    with open(sys.argv[1], "wb") as f:
        f.write(out)
    print(f"{sys.argv[1]}: {len(out)} bytes, {len(packets)} packets, pre-skip {preskip}, {SAMPLES} samples of {FREQUENCY} Hz")


if __name__ == "__main__":
    main()
