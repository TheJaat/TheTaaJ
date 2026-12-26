#!/usr/bin/env python3
"""vnc-grab.py - the screen of a QEMU machine, through its VNC server, as
a PPM (K229, k229-compose-1).

    usage: vnc-grab.py SOCKET OUT.ppm

SOCKET is QEMU's `-vnc unix:SOCKET` (no password). Why not the monitor's
`screendump`: once a virtio GPU with VIRGL scans out a GL texture, QEMU
10.2's `qemu_console_surface()` gives no surface for it (only for
SCANOUT_SURFACE), so screendump fails with "no surface" on every frame
the GPU's path shows. `-display egl-headless` reads each flushed scanout
back into the console's 2D surface for VNC (its egl_scanout_flush), so
over VNC the picture is what the host's GPU composed.

One full, raw (encoding 0) framebuffer update at 32 bits a pixel. Exits
0 with the picture written, or 1 saying what went wrong.
"""
import socket
import struct
import sys


def fail(what):
    print(f"vnc-grab: {what}")
    sys.exit(1)


def exactly(sock, count):
    data = bytearray()
    while len(data) < count:
        piece = sock.recv(count - len(data))
        if not piece:
            fail(f"the server closed after {len(data)} of {count} bytes")
        data += piece
    return bytes(data)


def main():
    if len(sys.argv) != 3:
        fail("usage: vnc-grab.py SOCKET OUT.ppm")
    sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
    sock.settimeout(10)
    try:
        sock.connect(sys.argv[1])
    except OSError as error:
        fail(f"cannot connect to {sys.argv[1]}: {error.strerror}")
    version = exactly(sock, 12)
    if not version.startswith(b"RFB 003."):
        fail(f"not a VNC server: {version!r}")
    sock.sendall(b"RFB 003.008\n")
    count = exactly(sock, 1)[0]
    if count == 0:
        length = struct.unpack(">I", exactly(sock, 4))[0]
        fail(f"refused: {exactly(sock, length).decode(errors='replace')}")
    types = exactly(sock, count)
    if 1 not in types:
        fail(f"no 'None' security offered: {list(types)}")
    sock.sendall(b"\x01")
    if struct.unpack(">I", exactly(sock, 4))[0] != 0:
        fail("security handshake failed")
    sock.sendall(b"\x01")  # shared
    width, height = struct.unpack(">HH", exactly(sock, 4))
    exactly(sock, 16)  # the server's pixel format
    exactly(sock, struct.unpack(">I", exactly(sock, 4))[0])  # its name
    # 32 bits, depth 24, little-endian, true colour, 255 a channel,
    # red at 16, green at 8, blue at 0.
    sock.sendall(struct.pack(">B3xBBBBHHHBBB3x", 0, 32, 24, 0, 1, 255, 255, 255, 16, 8, 0))
    sock.sendall(struct.pack(">BxHi", 2, 1, 0))  # raw only
    sock.sendall(struct.pack(">BBHHHH", 3, 0, 0, 0, width, height))
    pixels = bytearray(width * height * 3)
    covered = 0
    while covered < width * height:
        kind = exactly(sock, 1)[0]
        if kind == 2:  # bell
            continue
        if kind == 3:  # cut text
            exactly(sock, 3)
            exactly(sock, struct.unpack(">I", exactly(sock, 4))[0])
            continue
        if kind != 0:
            fail(f"unexpected message {kind}")
        exactly(sock, 1)
        rects = struct.unpack(">H", exactly(sock, 2))[0]
        for _ in range(rects):
            x, y, w, h, encoding = struct.unpack(">HHHHi", exactly(sock, 12))
            if encoding != 0:
                fail(f"encoding {encoding}, not raw")
            data = exactly(sock, w * h * 4)
            for row in range(h):
                for col in range(w):
                    b, g, r = data[(row * w + col) * 4:(row * w + col) * 4 + 3]
                    at = ((y + row) * width + x + col) * 3
                    pixels[at:at + 3] = bytes((r, g, b))
            covered += w * h
    with open(sys.argv[2], "wb") as out:
        out.write(b"P6\n%d %d\n255\n" % (width, height) + bytes(pixels))
    print(f"vnc-grab: {width}x{height} written to {sys.argv[2]}")


main()
