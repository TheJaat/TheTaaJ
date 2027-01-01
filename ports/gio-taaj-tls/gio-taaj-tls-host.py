#!/usr/bin/env python3
"""gio-taaj-tls-host.py - the servers gio-taaj-tls-test talks to
(webkit-1, docs/design/gio-tls.md section 10), on this host.

  usage: gio-taaj-tls-host.py PORTS LOG CERTS [host]

CERTS holds the run's certificates (tools/gio-taaj-tls-test.sh makes
them): good.pem (good.taaj.test, under ca.pem), expired.pem, other.pem
(under a CA the machine does not trust), each with its .key.pem. Every
server listens on all addresses, on a port of its own; PORTS is written
last ("NAME PORT" lines), once every server is ready. LOG gets a line
per thing a server saw, flushed at once:

  ACCEPT NAME                       a TCP connection
  TLS NAME VERSION CIPHER ALPN      a handshake done (ALPN "-" for none)
  TLS-FAILED NAME REASON            a handshake failed (the client's alert)
  H2 NAME STREAM BYTES              an HTTP/2 request answered (its body's size)
  HTTP NAME REQUEST-LINE            an HTTP/1 request answered
  SENT NAME WHAT                    what a mode sent that the test checks

Servers (TLS 1.3 unless said; each certificate chain includes its CA):
  s13, s12          openssl s_server -www, TLS 1.3 only / TLS 1.2 only,
                    ALPN h2 and http/1.1 (GIO's own fetches)
  h2-13, h2-12      ALPN h2 (else HTTP/1.1): HTTP/2 answered by hand - no
                    HPACK decoder: each request's HEADERS (and DATA up to
                    END_STREAM) gets a fixed response. TLS 1.2's server
                    SETTINGS leave in the same segment as its Finished.
  h1                no ALPN: HTTP/1.1
  refuse            the same, for the names and trusts that must be refused
  expired, other    the expired leaf; the leaf under the other CA
  trunc-len         HTTP/1.1, Content-Length 100, 50 bytes, then TCP's end
                    without close_notify
  trunc-close       HTTP/1.0, a body ended by the connection: TCP's end
                    without close_notify
  clean             the same, ended by close_notify
  quiet             the handshake, then nothing
  silent            TCP only: nothing is ever sent
  greet12           TLS 1.2: a greeting sent in the same segment as the
                    server's Finished (the handshake's last read holds
                    application data too)
  bad12             the same, and then a record that fails its check, in
                    that one segment
and with `host` (the host test only):
  echo              every byte back
  sink              the handshake, then never reads
  keyupdate         openssl s_server (TLS 1.3, -msg, one client) that sends
                    a KeyUpdate asking for the client's once it is
                    connected, then "after-update"
"""
import os
import signal
import socket
import ssl
import struct
import subprocess
import sys
import threading
import time

PORTS, LOG, CERTS = sys.argv[1], sys.argv[2], sys.argv[3]
HOST_EXTRAS = len(sys.argv) > 4 and sys.argv[4] == "host"
LOCK = threading.Lock()
PAGE = b"gio-taaj-tls-test: a page over HTTP/2\n"
PAGE1 = b"gio-taaj-tls-test: a page over HTTP/1.1\n"
BODY = b"0123456789" * 10
GREETING = b"greeting sent with the server's Finished\n"
CHILDREN = []  # the openssl s_server processes, stopped at the end


def log(line):
    with LOCK, open(LOG, "a") as f:
        f.write(line + "\n")


def cert(name):
    return os.path.join(CERTS, name + ".pem"), os.path.join(CERTS, name + ".key.pem")


def context(name, version, alpn):
    ctx = ssl.SSLContext(ssl.PROTOCOL_TLS_SERVER)
    ctx.minimum_version = version
    ctx.maximum_version = version
    chain, key = cert(name)
    # The chain file holds the leaf and its CA (the chain sent).
    ctx.load_cert_chain(chain + ".chain", key)
    if alpn:
        ctx.set_alpn_protocols(alpn)
    return ctx


class Peer:
    """A TLS server connection through memory BIOs, so that what goes on
    the wire, and when, is this script's: close_notify or not, and which
    bytes leave together."""

    def __init__(self, sock, ctx):
        self.sock = sock
        self.inc = ssl.MemoryBIO()
        self.out = ssl.MemoryBIO()
        self.obj = ctx.wrap_bio(self.inc, self.out, server_side=True)

    def flush(self):
        data = self.out.read()
        if data:
            self.sock.sendall(data)

    def fill(self):
        data = self.sock.recv(65536)
        if not data:
            return False
        # ACK at once (Linux leaves quick-ACK mode by itself): a client
        # with a small send buffer waits for ACKs, not for delayed ones.
        if hasattr(socket, "TCP_QUICKACK"):
            self.sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_QUICKACK, 1)
        self.inc.write(data)
        return True

    def handshake(self, hold=False):
        """The handshake; with `hold`, the server's last flight is kept
        for the caller to send with its own bytes."""
        while True:
            try:
                self.obj.do_handshake()
                break
            except ssl.SSLWantReadError:
                self.flush()
                if not self.fill():
                    raise EOFError("the client closed during the handshake")
        if not hold:
            self.flush()

    def recv(self):
        """Plaintext; b'' at close_notify; None at TCP's end without it."""
        while True:
            try:
                return self.obj.read(65536)
            except ssl.SSLWantReadError:
                self.flush()
                if not self.fill():
                    return None
            except ssl.SSLZeroReturnError:
                return b""

    def send(self, data, flush=True):
        self.obj.write(data)
        if flush:
            self.flush()

    def close_notify(self):
        try:
            self.obj.unwrap()
        except (ssl.SSLWantReadError, ssl.SSLError):
            pass
        self.flush()

    def cut(self):
        """TCP's end, no close_notify."""
        try:
            self.sock.shutdown(socket.SHUT_RDWR)
        except OSError:
            pass


def read_head(peer, pending):
    while b"\r\n\r\n" not in pending:
        data = peer.recv()
        if not data:
            return None, pending
        pending += data
    head, rest = pending.split(b"\r\n\r\n", 1)
    return head, rest


def http1(name, peer):
    pending = b""
    while True:
        head, pending = read_head(peer, pending)
        if head is None:
            return
        line = head.split(b"\r\n", 1)[0].decode("latin-1")
        length = 0
        for field in head.split(b"\r\n")[1:]:
            key, _, value = field.partition(b":")
            if key.strip().lower() == b"content-length":
                length = int(value.strip())
        while len(pending) < length:
            data = peer.recv()
            if not data:
                return
            pending += data
        pending = pending[length:]
        log("HTTP %s %s" % (name, line))
        peer.send(b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: %d\r\n\r\n" % len(PAGE1) + PAGE1)


def frame(kind, flags, stream, payload=b""):
    return struct.pack(">I", len(payload))[1:] + bytes([kind, flags]) + struct.pack(">I", stream) + payload


def h2_response(body):
    length = str(len(body)).encode()
    # :status 200 (static 8); content-length (static 28) and content-type
    # (static 31) as literals without indexing.
    block = b"\x88" + b"\x0f\x0d" + bytes([len(length)]) + length + b"\x0f\x10\x0atext/plain"
    return block


def http2(name, peer, coalesce):
    preface = b"PRI * HTTP/2.0\r\n\r\nSM\r\n\r\n"
    settings = frame(4, 0, 0)
    peer.send(settings, flush=not coalesce)
    if coalesce:
        peer.flush()
    pending = b""
    bodies = {}
    while len(pending) < len(preface):
        data = peer.recv()
        if not data:
            return
        pending += data
    if pending[: len(preface)] != preface:
        log("H2-BAD-PREFACE %s" % name)
        return
    pending = pending[len(preface):]
    while True:
        while len(pending) < 9 or len(pending) < 9 + int.from_bytes(pending[:3], "big"):
            data = peer.recv()
            if not data:
                return
            pending += data
        length = int.from_bytes(pending[:3], "big")
        kind, flags = pending[3], pending[4]
        stream = struct.unpack(">I", pending[5:9])[0] & 0x7FFFFFFF
        payload = pending[9 : 9 + length]
        pending = pending[9 + length :]
        end = False
        if kind == 4 and not flags & 1:
            peer.send(frame(4, 1, 0))
        elif kind == 6 and not flags & 1:
            peer.send(frame(6, 1, 0, payload))
        elif kind == 7:
            return
        elif kind == 1:
            bodies[stream] = 0
            end = bool(flags & 1)
        elif kind == 0:
            data_length = length
            if flags & 8:
                data_length = length - 1 - payload[0]
            bodies[stream] = bodies.get(stream, 0) + data_length
            if length:
                peer.send(frame(8, 0, 0, struct.pack(">I", length)) + frame(8, 0, stream, struct.pack(">I", length)))
            end = bool(flags & 1)
        if end:
            size = bodies.pop(stream, 0)
            body = PAGE if size == 0 else b"%d" % size
            peer.send(frame(1, 4, stream, h2_response(body)) + frame(0, 1, stream, body))
            log("H2 %s %d %d" % (name, stream, size))


def serve(name, sock, ctx):
    peer = None
    try:
        log("ACCEPT %s" % name)
        if ctx is None:  # silent
            while sock.recv(65536):
                pass
            return
        peer = Peer(sock, ctx)
        hold = name in ("greet12", "h2-12", "bad12")
        try:
            peer.handshake(hold=hold)
        except ssl.SSLError as e:
            try:
                peer.flush()
            except OSError:
                pass
            log("TLS-FAILED %s %s" % (name, e.reason or e))
            return
        except (EOFError, OSError) as e:
            log("TLS-FAILED %s %s" % (name, e))
            return
        log("TLS %s %s %s %s" % (name, peer.obj.version(), peer.obj.cipher()[0], peer.obj.selected_alpn_protocol() or "-"))
        if name == "bad12":
            # Finished, the greeting and a record that is not TLS's (its
            # tag cannot be right) in one segment.
            peer.obj.write(GREETING)
            peer.sock.sendall(peer.out.read() + b"\x17\x03\x03\x00\x20" + b"\x00" * 32)
            log("SENT bad12 greeting and a bad record with Finished")
            while peer.recv():
                pass
        elif name == "greet12":
            peer.send(GREETING, flush=False)
            peer.flush()
            log("SENT greet12 greeting with Finished")
            while peer.recv():
                pass
        elif name in ("h2-13", "h2-12"):
            if peer.obj.selected_alpn_protocol() == "h2":
                http2(name, peer, coalesce=name == "h2-12")
            else:
                peer.flush()
                http1(name, peer)
        elif name in ("h1", "refuse", "expired", "other"):
            http1(name, peer)
        elif name in ("trunc-len", "trunc-close", "clean"):
            head, _ = read_head(peer, b"")
            if head is None:
                return
            log("HTTP %s %s" % (name, head.split(b"\r\n", 1)[0].decode("latin-1")))
            if name == "trunc-len":
                peer.send(b"HTTP/1.1 200 OK\r\nContent-Length: 100\r\n\r\n" + BODY[:50])
                time.sleep(0.2)
                peer.cut()
                log("SENT trunc-len cut")
            else:
                peer.send(b"HTTP/1.0 200 OK\r\n\r\n" + BODY)
                time.sleep(0.2)
                if name == "clean":
                    peer.close_notify()
                    log("SENT clean close_notify")
                else:
                    peer.cut()
                    log("SENT trunc-close cut")
        elif name == "quiet":
            while peer.recv():
                pass
        elif name == "echo":
            while True:
                data = peer.recv()
                if not data:
                    break
                peer.send(data)
        elif name == "sink":
            time.sleep(20)
    except (OSError, ssl.SSLError, EOFError) as e:
        log("ERROR %s %s" % (name, e))
    finally:
        try:
            sock.close()
        except OSError:
            pass


def listener(name, ctx, small=False):
    server = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    if small:
        server.setsockopt(socket.SOL_SOCKET, socket.SO_RCVBUF, 4096)
        server.setsockopt(socket.SOL_SOCKET, socket.SO_SNDBUF, 4096)
    server.bind(("0.0.0.0", 0))
    server.listen(16)

    def loop():
        while True:
            sock, _ = server.accept()
            # Each small frame at once (no Nagle wait for the peer's ACK).
            sock.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
            threading.Thread(target=serve, args=(name, sock, ctx), daemon=True).start()

    threading.Thread(target=loop, daemon=True).start()
    return server.getsockname()[1]


def free_port():
    s = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    s.bind(("0.0.0.0", 0))
    port = s.getsockname()[1]
    s.close()
    return port


def wait_listening(port, process, what):
    for _ in range(100):
        if process.poll() is not None:
            sys.exit("%s ended at once" % what)
        try:
            socket.create_connection(("127.0.0.1", port), timeout=0.2).close()
            return
        except OSError:
            time.sleep(0.1)
    sys.exit("%s did not start" % what)


def main():
    for name in ("good", "expired", "other"):
        chain, _ = cert(name)
        ca = os.path.join(CERTS, "other-ca.pem" if name == "other" else "ca.pem")
        with open(chain + ".chain", "wb") as f:
            f.write(open(chain, "rb").read() + open(ca, "rb").read())
    v13, v12 = ssl.TLSVersion.TLSv1_3, ssl.TLSVersion.TLSv1_2
    ports = {}
    good, key = cert("good")
    for name, version in (("s13", "-tls1_3"), ("s12", "-tls1_2")):
        port = free_port()
        # s_server's version flags: only this version.
        process = subprocess.Popen(
            ["openssl", "s_server", "-quiet", "-accept", str(port), "-cert", good, "-key", key,
             "-cert_chain", os.path.join(CERTS, "ca.pem"), "-www", version, "-alpn", "h2,http/1.1"],
            stdin=subprocess.DEVNULL, stdout=open(LOG + "." + name, "w"), stderr=subprocess.STDOUT)
        CHILDREN.append(process)
        wait_listening(port, process, "openssl s_server " + name)
        ports[name] = port
    ports["h2-13"] = listener("h2-13", context("good", v13, ["h2", "http/1.1"]))
    ports["h2-12"] = listener("h2-12", context("good", v12, ["h2", "http/1.1"]))
    ports["h1"] = listener("h1", context("good", v13, None))
    ports["refuse"] = listener("refuse", context("good", v13, None))
    ports["expired"] = listener("expired", context("expired", v13, None))
    ports["other"] = listener("other", context("other", v13, None))
    for name in ("trunc-len", "trunc-close", "clean", "quiet"):
        ports[name] = listener(name, context("good", v13, None))
    ports["silent"] = listener("silent", None)
    ports["greet12"] = listener("greet12", context("good", v12, None))
    ports["bad12"] = listener("bad12", context("good", v12, None))
    if HOST_EXTRAS:
        ports["echo"] = listener("echo", context("good", v13, None))
        ports["sink"] = listener("sink", context("good", v13, None), small=True)
        port = free_port()
        # One client, once (the test's); listening is seen in its output
        # (ACCEPT), not by connecting - a probe would be that client.
        process = subprocess.Popen(
            ["openssl", "s_server", "-accept", str(port), "-cert", good, "-key", key, "-cert_chain",
             os.path.join(CERTS, "ca.pem"), "-tls1_3", "-msg", "-naccept", "1"],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT)
        CHILDREN.append(process)
        listening = threading.Event()

        def keyupdate():
            with open(LOG + ".keyupdate", "wb") as out:
                asked = False
                for line in process.stdout:
                    out.write(line)
                    out.flush()
                    if line.startswith(b"ACCEPT"):
                        listening.set()
                    if not asked and line.startswith(b"CIPHER is"):
                        asked = True
                        time.sleep(0.3)
                        # K: a KeyUpdate asking the client for its own.
                        process.stdin.write(b"K\n")
                        process.stdin.flush()
                        time.sleep(0.3)
                        process.stdin.write(b"after-update\n")
                        process.stdin.flush()
                        log("SENT keyupdate K")

        threading.Thread(target=keyupdate, daemon=True).start()
        if not listening.wait(10):
            sys.exit("openssl s_server keyupdate did not start")
        ports["keyupdate"] = port
    with open(PORTS + ".part", "w") as f:
        for name, port in ports.items():
            f.write("%s %d\n" % (name, port))
    os.rename(PORTS + ".part", PORTS)
    while True:
        time.sleep(1)


if __name__ == "__main__":
    # SIGTERM (the script's stop) ends main through its finally, which
    # stops the openssl s_server children.
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    try:
        main()
    except KeyboardInterrupt:
        pass
    finally:
        for child in CHILDREN:
            child.kill()
