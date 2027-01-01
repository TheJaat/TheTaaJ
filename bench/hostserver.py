#!/usr/bin/env python3
"""hostserver.py - the host's side of taajbench's network measurements
(bench-1). One TCP port on 127.0.0.1, which a guest on QEMU's user-mode
network reaches as 10.0.2.2. Each connection starts with one line:

    sink N      read N bytes, then answer one byte
    source N    write N bytes, then close
    echo        echo everything back until the guest closes
    close       answer one byte and close (connections a second)

    usage: hostserver.py PORTFILE   (writes the port it listens on)
"""

import socket
import sys
import threading

CHUNK = 1 << 16


def header(conn):
    line = b""
    while not line.endswith(b"\n") and len(line) < 64:
        byte = conn.recv(1)
        if not byte:
            return None
        line += byte
    return line.decode("ascii", "replace").split()


def serve(conn):
    with conn:
        words = header(conn)
        if not words:
            return
        if words[0] == "sink":
            left = int(words[1])
            while left > 0:
                data = conn.recv(min(CHUNK * 4, left))
                if not data:
                    return
                left -= len(data)
            conn.sendall(b"k")
        elif words[0] == "source":
            left = int(words[1])
            block = b"r" * CHUNK
            while left > 0:
                piece = block[:min(CHUNK, left)]
                conn.sendall(piece)
                left -= len(piece)
            conn.shutdown(socket.SHUT_WR)
            while conn.recv(CHUNK):
                pass
        elif words[0] == "echo":
            while True:
                data = conn.recv(CHUNK)
                if not data:
                    return
                conn.sendall(data)
        elif words[0] == "close":
            conn.sendall(b"k")


def main():
    listener = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    listener.bind(("127.0.0.1", 0))
    listener.listen(64)
    with open(sys.argv[1], "w") as out:
        out.write("%d\n" % listener.getsockname()[1])
    while True:
        conn, _ = listener.accept()
        conn.setsockopt(socket.IPPROTO_TCP, socket.TCP_NODELAY, 1)
        threading.Thread(target=serve, args=(conn,), daemon=True).start()


if __name__ == "__main__":
    main()
