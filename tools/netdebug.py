#!/usr/bin/env python3
"""netdebug.py - the host's end of TheTaaJ's debugging over the network (K225).

A TheTaaJ booted with `netdebug=OURS,HOST[:PORT]` on its command line sends
its kernel log, and its last words when it stops, as UDP datagrams from port
6666 to HOST:PORT. This prints them as they come, and keeps them in a file.

    tools/netdebug.py [--port 6666] [--log FILE] [--ready FILE] [--seconds N]
                      [--gdb TCP_PORT --kernel ADDRESS[:PORT] [--token HEX]]

  --port    the UDP port to listen on (the option's PORT; 6666 if none)
  --log     also append everything received to FILE
  --ready   write FILE once listening (for tests: the port is bound)
  --seconds stop after N seconds (default: never)
  --gdb     for a kernel built with gdb-stub: listen on TCP_PORT for gdb
            (`target remote :TCP_PORT`), and carry its bytes to the
            kernel's UDP port 6667 at ADDRESS (--kernel), the answers back
  --token   the kernel's netdebug=...,token=HEX: each gdb connection's first
            datagram starts "taaj-gdb-token:HEX" and a newline, which starts
            the kernel's gdb session (k225-rest-2); without it the kernel
            takes gdb's datagrams only in a virtual machine

The boot's first lines - what the kernel said before its card was up, from its
first line on - come first, once the kernel has found this host, each begun
with "[late] " (k225-netdebug-1): they were kept in the kernel's memory and
were not sent when said. If the kernel had more of them than it keeps, one
late line in their middle says how many bytes were lost there.

Run it on the machine named HOST, on the same network as the PC: there is no
router in between (the kernel asks for HOST's MAC by ARP). Under QEMU's user
network (`-netdev user`), HOST is 10.0.2.2 and the datagrams arrive here on
127.0.0.1:PORT.

gdb: a kernel built with the gdb-stub feature and booted with netdebug= waits
for gdb on its card's UDP port 6667. `--gdb 1234 --kernel 10.0.2.15` here and
`target remote :1234` in gdb: each read from gdb goes as one datagram, each of
the kernel's answers comes back on the same socket. (Under QEMU's user network
the kernel's port is forwarded: hostfwd=udp:127.0.0.1:H-:6667, then
--kernel 127.0.0.1:H.)
"""

import argparse
import select
import socket
import sys
import time


def address(text, port):
    host, _, given = text.partition(":")
    return (host, int(given) if given else port)


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[1])
    parser.add_argument("--port", type=int, default=6666)
    parser.add_argument("--log")
    parser.add_argument("--ready")
    parser.add_argument("--seconds", type=float)
    parser.add_argument("--gdb", type=int)
    parser.add_argument("--kernel")
    parser.add_argument("--token")
    options = parser.parse_args()
    if options.gdb is not None and not options.kernel:
        parser.error("--gdb needs --kernel ADDRESS[:PORT]")

    listener = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    listener.bind(("0.0.0.0", options.port))
    gdb_server = gdb_udp = gdb_client = None
    if options.gdb is not None:
        kernel = address(options.kernel, 6667)
        gdb_server = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
        gdb_server.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
        gdb_server.bind(("127.0.0.1", options.gdb))
        gdb_server.listen(1)
        gdb_udp = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
        gdb_udp.connect(kernel)
    if options.ready:
        with open(options.ready, "w") as ready:
            ready.write(f"{options.port}\n")
    log = open(options.log, "ab") if options.log else None
    end = time.monotonic() + options.seconds if options.seconds else None
    datagrams = gdb_in = gdb_out = late = 0
    # The session's token, before the first datagram of each connection.
    token_line = f"taaj-gdb-token:{options.token}\n".encode() if options.token else b""
    send_token = False
    try:
        while True:
            timeout = None
            if end is not None:
                timeout = end - time.monotonic()
                if timeout <= 0:
                    break
            sockets = [listener] + [s for s in (gdb_server, gdb_udp, gdb_client) if s is not None]
            readable, _, _ = select.select(sockets, [], [], timeout)
            if not readable:
                break
            for ready in readable:
                if ready is listener:
                    payload, _ = listener.recvfrom(65536)
                    datagrams += 1
                    late += payload.count(b"\n[late] ") + payload.startswith(b"[late] ")
                    sys.stdout.buffer.write(payload)
                    sys.stdout.buffer.flush()
                    if log:
                        log.write(payload)
                        log.flush()
                elif ready is gdb_server:
                    if gdb_client is not None:
                        gdb_client.close()
                    gdb_client, _ = gdb_server.accept()
                    send_token = bool(token_line)
                elif ready is gdb_client:
                    data = gdb_client.recv(1400)
                    if not data:
                        gdb_client.close()
                        gdb_client = None
                        continue
                    gdb_out += len(data)
                    if send_token:
                        data = token_line + data
                        send_token = False
                    gdb_udp.send(data)
                elif ready is gdb_udp:
                    try:
                        data = gdb_udp.recv(65536)
                    except ConnectionRefusedError:
                        continue
                    gdb_in += len(data)
                    if gdb_client is not None:
                        gdb_client.sendall(data)
    except KeyboardInterrupt:
        pass
    finally:
        if log:
            log.close()
    print(f"\nnetdebug: {datagrams} datagram(s) of log received, about {late} of the boot's first lines sent late; gdb: {gdb_out} bytes sent, {gdb_in} received", file=sys.stderr)


if __name__ == "__main__":
    main()
