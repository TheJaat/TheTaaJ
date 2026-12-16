#!/usr/bin/env python3
"""vorbis-fixtures.py DIR: the Vorbis decoder's test files (K238), made by
the reference encoder - libvorbisenc, through Python's ctypes - so that
`vorbis/`'s host tests check our decoder against files it did not write
itself, and against the reference decoder's output.

Each NAME.ogg comes with NAME.f32: what libvorbis (its own decoder,
vorbis_synthesis, with libogg reading the pages) makes of it - the
samples, interleaved, as little-endian 32-bit floats. Vorbis is lossy
and libvorbis decodes in floating point, so the tests compare within a
tolerance, not bit for bit (see src/tests.rs).

The reference decoding is the usual libvorbis loop: every packet through
vorbis_synthesis and vorbis_synthesis_blockin, and the samples taken
with vorbis_synthesis_pcmout after each one; libvorbis trims the end of
the stream by the last page's granule position itself.

The signals are chosen to reach what the encoder writes: silence (unused
floors), tones and chirps (long blocks), clicks after silence (short
blocks and the switches between block sizes), noise, stereo that is
nearly mono (coupling), mono, 3 to 8 channels, the rates from 8 to 48
kHz, and the lowest and highest qualities. They are short, so the
committed files stay small: the reference samples, 4 bytes each, are
most of it.

The files are committed (vorbis/testdata); this script is how they were
made, on TheJat-WSL (Ubuntu's libvorbis 1.3.7: libvorbis.so.0.4.9,
libvorbisenc.so.2.0.12, libogg.so.0.8.6), and how to
make them again on a host that has libvorbis, libvorbisenc and libogg
(no development files needed: only the shared libraries). Run it with
python3 -I.
"""
import array
import ctypes
import math
import os
import random
import struct
import sys

ogg = ctypes.CDLL("libogg.so.0")
vorbis = ctypes.CDLL("libvorbis.so.0")
venc = ctypes.CDLL("libvorbisenc.so.2")


class Page(ctypes.Structure):
    _fields_ = [("header", ctypes.c_void_p), ("header_len", ctypes.c_long),
                ("body", ctypes.c_void_p), ("body_len", ctypes.c_long)]


class Packet(ctypes.Structure):
    _fields_ = [("packet", ctypes.c_void_p), ("bytes", ctypes.c_long), ("b_o_s", ctypes.c_long),
                ("e_o_s", ctypes.c_long), ("granulepos", ctypes.c_int64), ("packetno", ctypes.c_int64)]


class Info(ctypes.Structure):
    _fields_ = [("version", ctypes.c_int), ("channels", ctypes.c_int), ("rate", ctypes.c_long),
                ("bitrate_upper", ctypes.c_long), ("bitrate_nominal", ctypes.c_long),
                ("bitrate_lower", ctypes.c_long), ("bitrate_window", ctypes.c_long),
                ("codec_setup", ctypes.c_void_p)]


def opaque():
    """Room for a library structure only passed by pointer
    (vorbis_dsp_state, vorbis_block, vorbis_comment, ogg_stream_state,
    ogg_sync_state): far more than any of them takes."""
    return ctypes.create_string_buffer(16384)


FLOATPP = ctypes.POINTER(ctypes.POINTER(ctypes.c_float))
vorbis.vorbis_analysis_buffer.restype = FLOATPP
vorbis.vorbis_analysis_buffer.argtypes = [ctypes.c_void_p, ctypes.c_int]
vorbis.vorbis_synthesis_pcmout.argtypes = [ctypes.c_void_p, ctypes.POINTER(FLOATPP)]
venc.vorbis_encode_init_vbr.argtypes = [ctypes.POINTER(Info), ctypes.c_long, ctypes.c_long, ctypes.c_float]
ogg.ogg_sync_buffer.restype = ctypes.c_void_p
ogg.ogg_sync_buffer.argtypes = [ctypes.c_void_p, ctypes.c_long]


def write_pages(out, stream, flush=False):
    page = Page()
    take = ogg.ogg_stream_flush if flush else ogg.ogg_stream_pageout
    while take(stream, ctypes.byref(page)):
        out += ctypes.string_at(page.header, page.header_len)
        out += ctypes.string_at(page.body, page.body_len)


def encode(channels_data, rate, quality, serial):
    """channels_data: a list per channel of floats in [-1, 1]. Returns
    the Ogg Vorbis file's bytes."""
    channels = len(channels_data)
    frames = len(channels_data[0])
    info = Info()
    vorbis.vorbis_info_init(ctypes.byref(info))
    if venc.vorbis_encode_init_vbr(ctypes.byref(info), channels, rate, quality) != 0:
        sys.exit(f"vorbis-fixtures: libvorbisenc refuses {channels} channels at {rate} Hz, quality {quality}")
    comment, dsp, block, stream = opaque(), opaque(), opaque(), opaque()
    vorbis.vorbis_comment_init(comment)
    vorbis.vorbis_comment_add_tag(comment, b"TITLE", b"vorbis-fixtures.py")
    vorbis.vorbis_analysis_init(dsp, ctypes.byref(info))
    vorbis.vorbis_block_init(dsp, block)
    ogg.ogg_stream_init(stream, serial)
    headers = [Packet(), Packet(), Packet()]
    vorbis.vorbis_analysis_headerout(dsp, comment, *[ctypes.byref(h) for h in headers])
    for h in headers:
        ogg.ogg_stream_packetin(stream, ctypes.byref(h))
    out = bytearray()
    # The identification header alone on the first page, the others
    # starting the second, as the specification asks.
    write_pages(out, stream, flush=True)
    packet = Packet()

    def drain():
        while vorbis.vorbis_analysis_blockout(dsp, block) == 1:
            vorbis.vorbis_analysis(block, None)
            vorbis.vorbis_bitrate_addblock(block)
            while vorbis.vorbis_bitrate_flushpacket(dsp, ctypes.byref(packet)):
                ogg.ogg_stream_packetin(stream, ctypes.byref(packet))
                write_pages(out, stream, flush=bool(packet.e_o_s))

    step = 1024
    for at in range(0, frames, step):
        n = min(step, frames - at)
        buffers = vorbis.vorbis_analysis_buffer(dsp, n)
        for c in range(channels):
            chunk = (ctypes.c_float * n)(*channels_data[c][at:at + n])
            ctypes.memmove(buffers[c], chunk, 4 * n)
        vorbis.vorbis_analysis_wrote(dsp, n)
        drain()
    vorbis.vorbis_analysis_wrote(dsp, 0)
    drain()
    write_pages(out, stream, flush=True)
    ogg.ogg_stream_clear(stream)
    vorbis.vorbis_block_clear(block)
    vorbis.vorbis_dsp_clear(dsp)
    vorbis.vorbis_comment_clear(comment)
    vorbis.vorbis_info_clear(ctypes.byref(info))
    return bytes(out)


def reference_decode(data):
    """libvorbis's decoding of an Ogg Vorbis file: (rate, channels,
    interleaved floats)."""
    sync, stream, comment, dsp, block = opaque(), opaque(), opaque(), opaque(), opaque()
    info = Info()
    ogg.ogg_sync_init(sync)
    buffer = ogg.ogg_sync_buffer(sync, len(data))
    ctypes.memmove(buffer, data, len(data))
    ogg.ogg_sync_wrote(sync, len(data))
    vorbis.vorbis_info_init(ctypes.byref(info))
    vorbis.vorbis_comment_init(comment)
    page, packet = Page(), Packet()
    headers = 0
    started = False
    out = array.array("f")
    while True:
        r = ogg.ogg_sync_pageout(sync, ctypes.byref(page))
        if r == 0:
            break
        if r < 0:
            continue
        if not started:
            ogg.ogg_stream_init(stream, ogg.ogg_page_serialno(ctypes.byref(page)))
            started = True
        ogg.ogg_stream_pagein(stream, ctypes.byref(page))
        while True:
            r = ogg.ogg_stream_packetout(stream, ctypes.byref(packet))
            if r == 0:
                break
            if r < 0:
                continue
            if headers < 3:
                if vorbis.vorbis_synthesis_headerin(ctypes.byref(info), comment, ctypes.byref(packet)) != 0:
                    sys.exit("vorbis-fixtures: libvorbis refuses a header it wrote")
                headers += 1
                if headers == 3:
                    vorbis.vorbis_synthesis_init(dsp, ctypes.byref(info))
                    vorbis.vorbis_block_init(dsp, block)
                continue
            if vorbis.vorbis_synthesis(block, ctypes.byref(packet)) == 0:
                vorbis.vorbis_synthesis_blockin(dsp, block)
            pcm = FLOATPP()
            while True:
                n = vorbis.vorbis_synthesis_pcmout(dsp, ctypes.byref(pcm))
                if n <= 0:
                    break
                planes = [array.array("f", ctypes.string_at(pcm[c], 4 * n)) for c in range(info.channels)]
                for i in range(n):
                    for c in range(info.channels):
                        out.append(planes[c][i])
                vorbis.vorbis_synthesis_read(dsp, n)
    rate, channels = info.rate, info.channels
    vorbis.vorbis_block_clear(block)
    vorbis.vorbis_dsp_clear(dsp)
    vorbis.vorbis_comment_clear(comment)
    vorbis.vorbis_info_clear(ctypes.byref(info))
    ogg.ogg_stream_clear(stream)
    ogg.ogg_sync_clear(sync)
    return rate, channels, out


def main():
    out = sys.argv[1]
    os.makedirs(out, exist_ok=True)
    rnd = random.Random(238238)
    serial = [1000]

    def make(name, rate, quality, channels_data):
        serial[0] += 1
        data = encode(channels_data, rate, quality, serial[0])
        r, c, pcm = reference_decode(data)
        frames = len(channels_data[0])
        assert (r, c) == (rate, len(channels_data)), name
        with open(f"{out}/{name}.ogg", "wb") as f:
            f.write(data)
        with open(f"{out}/{name}.f32", "wb") as f:
            if sys.byteorder != "little":
                pcm.byteswap()
            f.write(pcm.tobytes())
        print(f"{name:16} {rate:6} Hz {c} ch  q {quality:5}  {frames:6} frames in, "
              f"{len(pcm) // c:6} out  {len(data):7} + {4 * len(pcm):7} bytes")

    sine = lambda f, rate, n, amp=0.5, phase=0.0: [amp * math.sin(2 * math.pi * f * t / rate + phase) for t in range(n)]
    noise = lambda n, amp: [rnd.uniform(-amp, amp) for _ in range(n)]

    # Silence: every floor unused, the smallest packets.
    make("silence-mono", 44100, 0.4, [[0.0] * 8820])
    # A chord, stereo, at the middle quality: long blocks, coupling.
    n = 13230
    left = [a + b for a, b in zip(sine(440, 44100, n, 0.4), sine(660, 44100, n, 0.2))]
    right = [a + b for a, b in zip(sine(440, 44100, n, 0.3, 0.5), sine(990, 44100, n, 0.2))]
    make("chord-stereo", 44100, 0.5, [left, right])
    # A chirp, mono, 48 kHz, at the highest quality.
    n = 24000
    make("chirp-q10", 48000, 1.0, [[0.6 * math.sin(2 * math.pi * (50 + 20000 * t / n / 2) * t / 48000) for t in range(n)]])
    # Noise, stereo, at the lowest quality.
    make("noise-q-1", 44100, -0.1, [noise(13230, 0.5), noise(13230, 0.5)])
    # Clicks after silence: short blocks and the switches between sizes.
    n = 22050
    clicks = [0.0] * n
    for start in range(2000, n - 400, 3100):
        for t in range(start, start + 300):
            clicks[t] = rnd.uniform(-0.9, 0.9) * math.exp(-(t - start) / 60)
    tone = sine(330, 44100, n, 0.05)
    make("clicks-stereo", 44100, 0.5, [[a + b for a, b in zip(clicks, tone)], [0.7 * a - b for a, b in zip(clicks, tone)]])
    # Nearly mono stereo at 32 kHz: the angle channel almost empty.
    n = 12800
    m = [a + b for a, b in zip(sine(523, 32000, n, 0.5), noise(n, 0.02))]
    make("nearmono-32k", 32000, 0.3, [m, [0.98 * x + 0.001 * math.sin(t / 7) for t, x in enumerate(m)]])
    # 3 channels at 22.05 kHz, 4 at 16 kHz (q 0), 5 at 44.1 kHz, 5.1 at
    # 48 kHz, 7.1 at 24 kHz: different signals in each channel.
    make("three-22k", 22050, 0.2, [sine(200 + 150 * c, 22050, 6615, 0.4) for c in range(3)])
    make("four-16k", 16000, 0.0, [sine(300, 16000, 4800, 0.4), noise(4800, 0.3), sine(1200, 16000, 4800, 0.3), [0.0] * 4800])
    make("five-44k", 44100, 0.6, [sine(220 * (c + 1), 44100, 6615, 0.3) for c in range(5)])
    six = [sine(250 + 100 * c, 48000, 5760, 0.3) for c in range(5)] + [sine(60, 48000, 5760, 0.6)]
    six[2] = [a + b for a, b in zip(six[2], clicks[:5760])]
    make("six-48k", 48000, 0.7, six)
    make("eight-24k", 24000, 0.4, [sine(150 * (c + 1), 24000, 3600, 0.25) if c % 3 else noise(3600, 0.2) for c in range(8)])
    # Low rates: 8 kHz at the lowest quality, 11.025 kHz at a high one.
    n = 4000
    make("speechlike-8k", 8000, -0.1, [[0.5 * math.sin(2 * math.pi * 140 * t / 8000) * (0.5 + 0.5 * math.sin(t / 300)) +
                                        0.1 * math.sin(2 * math.pi * 900 * t / 8000) for t in range(n)]])
    make("mono-11k", 11025, 0.9, [[a + b for a, b in zip(sine(700, 11025, 5512, 0.5), noise(5512, 0.05))]])
    # Tones and noise, stereo, 48 kHz, highest quality.
    make("mix-48k-q10", 48000, 1.0, [[a + b for a, b in zip(sine(1000, 48000, 12000, 0.4), noise(12000, 0.1))],
                                      [a + b for a, b in zip(sine(1500, 48000, 12000, 0.4), noise(12000, 0.1))]])
    # A full-scale square wave: samples past 1 after decoding (the
    # 16-bit output must clip them).
    make("square-22k", 22050, 0.3, [[1.0 if (t // 25) % 2 else -1.0 for t in range(4410)]] * 2)
    # Shorter than a block: one audio page, both ends trimmed.
    make("tiny", 44100, 0.5, [sine(1000, 44100, 100, 0.5)])


if __name__ == "__main__":
    main()
