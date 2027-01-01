"""Host tests of wcache.py (K214): `python3 tools/wcache_test.py`.

The cache alone, and its NBD server spoken to as QEMU speaks: the
handshake, writes, reads, a flush and the cut."""
import os
import random
import socket
import struct
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import wcache  # noqa: E402

S = wcache.SECTOR


class Fixed:
    """A random source whose every draw is `value`."""

    def __init__(self, value):
        self.value = value

    def random(self):
        return self.value


class CacheTest(unittest.TestCase):
    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.path = os.path.join(self.dir.name, "disk")
        with open(self.path, "wb") as f:
            f.write(b"\x11" * (64 * S))

    def tearDown(self):
        self.dir.cleanup()

    def image(self, offset, length):
        with open(self.path, "rb") as f:
            f.seek(offset)
            return f.read(length)

    def test_reads_see_writes_the_image_does_not(self):
        c = wcache.Cache(self.path)
        c.write(2 * S, b"\x22" * (2 * S))
        self.assertEqual(c.read(S, 4 * S), b"\x11" * S + b"\x22" * (2 * S) + b"\x11" * S)
        self.assertEqual(self.image(2 * S, 2 * S), b"\x11" * (2 * S))
        c.close()

    def test_a_read_across_part_of_a_sector(self):
        c = wcache.Cache(self.path)
        c.write(S, b"\x33" * S)
        self.assertEqual(c.read(S + 100, 600), b"\x33" * (S - 100) + b"\x11" * (600 - S + 100))
        c.close()

    def test_a_flush_puts_them_in_the_image(self):
        c = wcache.Cache(self.path)
        c.write(0, b"\x22" * S)
        c.flush()
        self.assertEqual(self.image(0, S), b"\x22" * S)
        self.assertEqual(c.overlay, {})
        self.assertEqual(c.cut(Fixed(0.0)), (0, 0))
        self.assertEqual(self.image(0, S), b"\x22" * S)
        c.close()

    def test_the_cut_loses_what_was_not_flushed(self):
        c = wcache.Cache(self.path)
        c.write(0, b"\x22" * S)
        c.flush()
        c.write(0, b"\x44" * S)
        c.write(3 * S, b"\x55" * S)
        self.assertEqual(c.cut(Fixed(0.9)), (0, 2))
        self.assertEqual(self.image(0, 4 * S), b"\x22" * S + b"\x11" * (3 * S))
        c.close()

    def test_the_cut_keeps_what_landed_in_order(self):
        c = wcache.Cache(self.path)
        c.write(0, b"\x22" * S)
        c.write(0, b"\x44" * S)
        self.assertEqual(c.cut(Fixed(0.0)), (2, 0))
        self.assertEqual(self.image(0, S), b"\x44" * S)
        c.close()

    def test_a_random_part_is_lost(self):
        c = wcache.Cache(self.path)
        for i in range(40):
            c.write(i * S, bytes([i + 0x20]) * S)
        kept, lost = c.cut(random.Random(7))
        self.assertEqual(kept + lost, 40)
        self.assertTrue(0 < kept < 40, (kept, lost))
        on = sum(1 for i in range(40) if self.image(i * S, S) == bytes([i + 0x20]) * S)
        self.assertEqual(on, kept)
        c.close()

    def test_an_honest_fua_write_is_kept(self):
        c = wcache.Cache(self.path)
        c.write(0, b"\x22" * S, fua=True)
        c.write(S, b"\x33" * S)
        self.assertEqual(c.cut(Fixed(0.9)), (1, 1))
        self.assertEqual(self.image(0, 2 * S), b"\x22" * S + b"\x11" * S)
        c.close()

    def test_a_lying_cache_loses_flushed_writes(self):
        c = wcache.Cache(self.path, lies=2)
        c.write(0, b"\x22" * S, fua=True)
        c.flush()
        c.write(S, b"\x33" * S)
        c.flush()
        # Not in the image yet: two closed epochs are still the cache's.
        self.assertEqual(self.image(0, 2 * S), b"\x11" * (2 * S))
        self.assertEqual(c.read(0, 2 * S), b"\x22" * S + b"\x33" * S)
        c.write(2 * S, b"\x44" * S)
        c.flush()
        # The first epoch is older than the last two: in the image.
        self.assertEqual(self.image(0, 2 * S), b"\x22" * S + b"\x11" * S)
        self.assertEqual(c.cut(Fixed(0.9)), (0, 2))
        self.assertEqual(self.image(0, 3 * S), b"\x22" * S + b"\x11" * (2 * S))
        c.close()

    def test_a_lying_cache_loses_a_fua_write_too(self):
        c = wcache.Cache(self.path, lies=2)
        c.write(0, b"\x22" * S, fua=True)
        self.assertEqual(c.cut(Fixed(0.9)), (0, 1))
        self.assertEqual(self.image(0, S), b"\x11" * S)
        c.close()

    def test_settling_leaves_a_newer_write_to_the_sector(self):
        c = wcache.Cache(self.path, lies=1)
        c.write(0, b"\x22" * S)
        c.flush()
        c.write(0, b"\x33" * S)
        c.flush()
        # The first write settled; the newer one is still read.
        self.assertEqual(self.image(0, S), b"\x22" * S)
        self.assertEqual(c.read(0, S), b"\x33" * S)
        c.close()

    def test_a_part_sector_write_is_merged(self):
        c = wcache.Cache(self.path)
        c.write(S + 10, b"\x66" * 20)
        self.assertEqual(c.read(S, S), b"\x11" * 10 + b"\x66" * 20 + b"\x11" * (S - 30))
        c.flush()
        self.assertEqual(self.image(S, S), b"\x11" * 10 + b"\x66" * 20 + b"\x11" * (S - 30))
        c.close()


class ServerTest(unittest.TestCase):
    """The server as QEMU's client speaks to it."""

    def setUp(self):
        self.dir = tempfile.TemporaryDirectory()
        self.path = os.path.join(self.dir.name, "disk")
        with open(self.path, "wb") as f:
            f.write(b"\x11" * (64 * S))
        self.cache = wcache.Cache(self.path)
        self.server = wcache.Server(self.cache, os.path.join(self.dir.name, "s"))

    def tearDown(self):
        self.server.stop()
        self.cache.close()
        self.dir.cleanup()

    def exactly(self, conn, n):
        return wcache._exactly(conn, n)

    def connect(self):
        conn = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        conn.connect(self.server.path)
        magic, opt, flags = struct.unpack(">QQH", self.exactly(conn, 18))
        self.assertEqual((magic, opt), (wcache.NBDMAGIC, wcache.IHAVEOPT))
        self.assertTrue(flags & wcache.FLAG_FIXED_NEWSTYLE)
        conn.sendall(struct.pack(">I", wcache.FLAG_FIXED_NEWSTYLE | wcache.FLAG_NO_ZEROES))
        # Structured replies asked for: refused.
        conn.sendall(struct.pack(">QII", wcache.IHAVEOPT, 8, 0))
        _, option, kind, length = struct.unpack(">QIII", self.exactly(conn, 20))
        self.assertEqual((option, kind, length), (8, wcache.REP_ERR_UNSUP, 0))
        name = b""
        data = struct.pack(">I", len(name)) + name + struct.pack(">H", 0)
        conn.sendall(struct.pack(">QII", wcache.IHAVEOPT, wcache.OPT_GO, len(data)) + data)
        _, option, kind, length = struct.unpack(">QIII", self.exactly(conn, 20))
        self.assertEqual((option, kind, length), (wcache.OPT_GO, wcache.REP_INFO, 12))
        info, size, tflags = struct.unpack(">HQH", self.exactly(conn, 12))
        self.assertEqual((info, size), (wcache.INFO_EXPORT, 64 * S))
        self.assertTrue(tflags & wcache.T_SEND_FLUSH)
        _, option, kind, length = struct.unpack(">QIII", self.exactly(conn, 20))
        self.assertEqual((kind, length), (wcache.REP_ACK, 0))
        return conn

    def request(self, conn, kind, offset=0, length=0, payload=b"", flags=0, cookie=9):
        conn.sendall(struct.pack(">IHHQQI", wcache.REQUEST_MAGIC, flags, kind, cookie, offset, length) + payload)
        magic, error, got = struct.unpack(">IIQ", self.exactly(conn, 16))
        self.assertEqual((magic, got), (wcache.SIMPLE_REPLY, cookie))
        data = self.exactly(conn, length) if kind == wcache.CMD_READ and not error else b""
        return error, data

    def test_stop_with_nobody_connected_is_at_once(self):
        import time
        began = time.monotonic()
        self.server.stop()
        self.assertLess(time.monotonic() - began, 2, "stop waited for the accept")
        self.assertFalse(os.path.exists(self.server.path))

    def test_stop_with_a_client_still_there_is_at_once(self):
        import time
        conn = self.connect()
        began = time.monotonic()
        self.server.stop()
        self.assertLess(time.monotonic() - began, 2, "stop waited for the client")
        conn.close()

    def test_write_read_flush_cut(self):
        conn = self.connect()
        self.assertEqual(self.request(conn, wcache.CMD_WRITE, 0, S, b"\x22" * S), (0, b""))
        self.assertEqual(self.request(conn, wcache.CMD_FLUSH), (0, b""))
        self.assertEqual(self.request(conn, wcache.CMD_WRITE, S, S, b"\x33" * S, cookie=10), (0, b""))
        self.assertEqual(self.request(conn, wcache.CMD_READ, 0, 2 * S, cookie=11), (0, b"\x22" * S + b"\x33" * S))
        # Past the end: an error, and the connection still works.
        self.assertEqual(self.request(conn, wcache.CMD_READ, 64 * S, S, cookie=12)[0], wcache.EINVAL)
        conn.close()
        self.server.thread.join(5)
        self.assertIsNone(self.server.error)
        self.assertEqual(self.cache.cut(Fixed(0.9)), (0, 1))
        with open(self.path, "rb") as f:
            self.assertEqual(f.read(2 * S), b"\x22" * S + b"\x11" * S)


if __name__ == "__main__":
    unittest.main()
