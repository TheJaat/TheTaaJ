#!/usr/bin/env python3
"""netstress-host.py PORT_FILE - the echo server netstress connects to
through the card (TheTaaJ K203 step 3), through QEMU's own network: the
machine connects to 10.0.2.2:PORT, QEMU to 127.0.0.1:PORT here.

A port of this host is chosen and written to PORT_FILE. Every byte sent
to it comes back; at the end of what is sent, the end. Each connection
in a thread of its own. Until SIGTERM.
"""
import os
import signal
import socket
import sys
import threading


def echo(conn):
    try:
        while True:
            part = conn.recv(1 << 16)
            if not part:
                break
            conn.sendall(part)
        conn.shutdown(socket.SHUT_WR)
    except OSError:
        pass  # dropped by the machine (netstress drops one in eight)
    finally:
        conn.close()


def main():
    server = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    server.bind(("127.0.0.1", 0))
    server.listen(64)
    with open(sys.argv[1] + ".tmp", "w") as f:
        f.write("%d\n" % server.getsockname()[1])
    os.rename(sys.argv[1] + ".tmp", sys.argv[1])
    signal.signal(signal.SIGTERM, lambda *_: sys.exit(0))
    while True:
        conn, _ = server.accept()
        threading.Thread(target=echo, args=(conn,), daemon=True).start()


main()
