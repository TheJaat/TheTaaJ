"""wcache.py - a disk with a write cache that loses writes (K214).

QEMU's disks in the fault tests are `cache=unsafe` files: everything the
guest wrote is in the image when QEMU is killed, as on a disk with no
write cache at all. A real disk answers a write once it is in its cache,
and keeps it only once a FLUSH (or a FUA write) has put it on the
medium; when the power goes, what was in the cache is lost - and the
part of it the disk had already written out is a random part, in no
order the guest chose.

This is that disk: a small NBD server QEMU's `nbd` driver connects to
(`-drive driver=nbd,server.type=unix,server.path=SOCKET`). Writes are
answered at once and kept in memory; reads see them; a FLUSH (or FUA)
puts them into the image file. `cut` is the power cut: of what was not
yet flushed, a random part reaches the image and the rest is lost.

`lies`: a cache that answers FLUSH before it is done. Its writes from the
last `lies` flushes are lost at the cut as unflushed ones are: what a
disk with a broken or lying cache does. A filesystem cannot be asked to
keep what was acked then; it can be asked to notice - checksums, and a
commit that did not land whole taken as not made - and never to hand
back wrong data (faults.py's `lies` kind checks that).

The cache is `Cache` (no sockets: wcache_test.py tests it alone), and
`Server` serves one QEMU connection with it in a thread.
"""
import os
import socket
import struct
import threading

SECTOR = 512

# NBD's numbers (the protocol's doc, "newstyle" negotiation).
NBDMAGIC = 0x4E42444D41474943
IHAVEOPT = 0x49484156454F5054
REPLY_MAGIC = 0x3E889045565A9
REQUEST_MAGIC = 0x25609513
SIMPLE_REPLY = 0x67446698
FLAG_FIXED_NEWSTYLE = 1
FLAG_NO_ZEROES = 2
OPT_EXPORT_NAME, OPT_ABORT, OPT_INFO, OPT_GO = 1, 2, 6, 7
REP_ACK, REP_INFO = 1, 3
REP_ERR_UNSUP = (1 << 31) + 1
INFO_EXPORT = 0
T_HAS_FLAGS, T_SEND_FLUSH, T_SEND_FUA = 1, 4, 8
CMD_READ, CMD_WRITE, CMD_DISC, CMD_FLUSH = 0, 1, 2, 3
CMD_FLAG_FUA = 1
EIO, EINVAL = 5, 22


class Cache:
    """The image file `path` behind a write cache.

    Writes go into `epochs[-1]`, the open epoch; a FLUSH closes it. Each
    write is (sequence, offset, bytes, durable): `durable` for a FUA
    write of an honest cache, which no cut loses. The image holds every
    epoch older than the last `lies` closed ones; `overlay` is what reads
    see over it: per sector, the newest cached write's bytes and its
    sequence number."""

    def __init__(self, path, lies=0):
        self.path = path
        self.lies = lies
        self.size = os.path.getsize(path)
        self.file = open(path, "r+b")
        self.epochs = [[]]
        self.overlay = {}
        self.sequence = 0
        self.writes = 0
        self.flushes = 0

    def close(self):
        self.file.close()

    def read(self, offset, length):
        self.file.seek(offset)
        data = bytearray(self.file.read(length))
        data += bytes(length - len(data))
        first = offset // SECTOR
        last = (offset + length - 1) // SECTOR
        for sector in range(first, last + 1):
            cached = self.overlay.get(sector)
            if cached is None:
                continue
            start = sector * SECTOR
            lo, hi = max(start, offset), min(start + SECTOR, offset + length)
            data[lo - offset:hi - offset] = cached[1][lo - start:hi - start]
        return bytes(data)

    def write(self, offset, data, fua=False):
        """Answered at once. Whole sectors only: a part is merged with
        what reads see now."""
        if offset % SECTOR or len(data) % SECTOR:
            head = offset - offset % SECTOR
            end = -(-(offset + len(data)) // SECTOR) * SECTOR
            merged = bytearray(self.read(head, end - head))
            merged[offset - head:offset - head + len(data)] = data
            offset, data = head, bytes(merged)
        self.sequence += 1
        self.writes += 1
        self.epochs[-1].append((self.sequence, offset, bytes(data), fua and not self.lies))
        for i in range(len(data) // SECTOR):
            self.overlay[offset // SECTOR + i] = (self.sequence, data[i * SECTOR:(i + 1) * SECTOR])

    def flush(self):
        """The open epoch closed; what is now older than the last `lies`
        closed epochs goes into the image."""
        self.flushes += 1
        self.epochs.append([])
        while len(self.epochs) > self.lies + 1:
            self._settle(self.epochs.pop(0))
        self.file.flush()

    def _settle(self, epoch):
        for sequence, offset, data, _ in epoch:
            self._put(offset, data)
            for i in range(len(data) // SECTOR):
                sector = offset // SECTOR + i
                if self.overlay.get(sector, (None,))[0] == sequence:
                    del self.overlay[sector]

    def _put(self, offset, data):
        self.file.seek(offset)
        self.file.write(data)

    def cut(self, rng, landed=0.5):
        """The power cut. Each write still in the cache reaches the image
        with chance `landed` (durable ones always), in the order they came
        - a part written out before the cut, the rest lost. Returns
        (writes kept, writes lost)."""
        kept = lost = 0
        for epoch in self.epochs:
            for _, offset, data, durable in epoch:
                if durable or rng.random() < landed:
                    self._put(offset, data)
                    kept += 1
                else:
                    lost += 1
        self.epochs = [[]]
        self.overlay = {}
        self.file.flush()
        return kept, lost


def _exactly(conn, n):
    data = bytearray()
    while len(data) < n:
        part = conn.recv(n - len(data))
        if not part:
            raise EOFError
        data += part
    return bytes(data)


class Server:
    """One QEMU's disk: listens on the Unix socket `socket_path` and serves
    the first connection with `cache`, in a thread, until QEMU goes."""

    def __init__(self, cache, socket_path):
        self.cache = cache
        self.path = socket_path
        if os.path.exists(socket_path):
            os.remove(socket_path)
        self.conn = None
        self.listener = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
        self.listener.bind(socket_path)
        self.listener.listen(1)
        self.lock = threading.Lock()
        self.error = None
        self.thread = threading.Thread(target=self._run, daemon=True)
        self.thread.start()

    def drive(self):
        """QEMU's -drive for this disk."""
        return f"driver=nbd,server.type=unix,server.path={self.path},if=none,cache=writeback,id=disk0"

    def stop(self):
        """After QEMU is gone: the thread ended, the socket removed."""
        # shutdown first: close alone does not wake a thread blocked in
        # accept() (Linux), which would cost the join its 10 s each time.
        for sock in (self.listener, self.conn):
            if sock is None:
                continue
            try:
                sock.shutdown(socket.SHUT_RDWR)
            except OSError:
                pass
            try:
                sock.close()
            except OSError:
                pass
        self.thread.join(10)
        if os.path.exists(self.path):
            os.remove(self.path)

    def _run(self):
        try:
            conn, _ = self.listener.accept()
        except OSError:
            return
        self.conn = conn
        try:
            with conn:
                if self._negotiate(conn):
                    self._serve(conn)
        except (EOFError, OSError):
            pass
        except Exception as error:  # the harness reports it
            self.error = repr(error)

    def _negotiate(self, conn):
        conn.sendall(struct.pack(">QQH", NBDMAGIC, IHAVEOPT, FLAG_FIXED_NEWSTYLE | FLAG_NO_ZEROES))
        (client,) = struct.unpack(">I", _exactly(conn, 4))
        flags = T_HAS_FLAGS | T_SEND_FLUSH | T_SEND_FUA
        while True:
            magic, option, length = struct.unpack(">QII", _exactly(conn, 16))
            if magic != IHAVEOPT:
                return False
            _exactly(conn, length)

            def reply(kind, data=b""):
                conn.sendall(struct.pack(">QIII", REPLY_MAGIC, option, kind, len(data)) + data)

            if option == OPT_EXPORT_NAME:
                tail = b"" if client & FLAG_NO_ZEROES else bytes(124)
                conn.sendall(struct.pack(">QH", self.cache.size, flags) + tail)
                return True
            if option in (OPT_GO, OPT_INFO):
                reply(REP_INFO, struct.pack(">HQH", INFO_EXPORT, self.cache.size, flags))
                reply(REP_ACK)
                if option == OPT_GO:
                    return True
            elif option == OPT_ABORT:
                reply(REP_ACK)
                return False
            else:
                # Structured replies, extended headers, lists: plain ones only.
                reply(REP_ERR_UNSUP)

    def _serve(self, conn):
        while True:
            magic, flags, kind, cookie, offset, length = struct.unpack(">IHHQQI", _exactly(conn, 28))
            if magic != REQUEST_MAGIC:
                return
            error, data = 0, b""
            with self.lock:
                if kind == CMD_WRITE:
                    payload = _exactly(conn, length)
                    if offset + length > self.cache.size:
                        error = EINVAL
                    else:
                        self.cache.write(offset, payload, bool(flags & CMD_FLAG_FUA))
                elif kind == CMD_READ:
                    if offset + length > self.cache.size:
                        error = EINVAL
                    else:
                        data = self.cache.read(offset, length)
                elif kind == CMD_FLUSH:
                    self.cache.flush()
                elif kind == CMD_DISC:
                    return
                else:
                    error = EINVAL
            conn.sendall(struct.pack(">IIQ", SIMPLE_REPLY, error, cookie) + (data if not error else b""))
