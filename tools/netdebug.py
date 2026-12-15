#!/usr/bin/env python3
"""netdebug.py - the host's end of TheTaaJ's debugging over the network (K225).

A TheTaaJ booted with `netdebug=OURS,HOST[:PORT]` on its command line sends
its kernel log, and its last words when it stops, as UDP datagrams from port
6666 to HOST:PORT. This prints them as they come, and keeps them in a file.

    tools/netdebug.py [--port 6666] [--log FILE] [--ready FILE] [--seconds N]

  --port    the UDP port to listen on (the option's PORT; 6666 if none)
  --log     also append everything received to FILE
  --ready   write FILE once listening (for tests: the port is bound)
  --seconds stop after N seconds (default: never)

Run it on the machine named HOST, on the same network as the PC: there is no
router in between (the kernel asks for HOST's MAC by ARP). Under QEMU's user
network (`-netdev user`), HOST is 10.0.2.2 and the datagrams arrive here on
127.0.0.1:PORT.

The gdb stub over the same card (the kernel's port 6667) is not served yet:
the kernel answers gdb's datagrams in a later step.
"""

import argparse
import socket
import sys
import time


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[1])
    parser.add_argument("--port", type=int, default=6666)
    parser.add_argument("--log")
    parser.add_argument("--ready")
    parser.add_argument("--seconds", type=float)
    options = parser.parse_args()

    listener = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    listener.bind(("0.0.0.0", options.port))
    if options.ready:
        with open(options.ready, "w") as ready:
            ready.write(f"{options.port}\n")
    log = open(options.log, "ab") if options.log else None
    end = time.monotonic() + options.seconds if options.seconds else None
    datagrams = 0
    try:
        while True:
            if end is not None:
                left = end - time.monotonic()
                if left <= 0:
                    break
                listener.settimeout(left)
            try:
                payload, sender = listener.recvfrom(65536)
            except socket.timeout:
                break
            datagrams += 1
            sys.stdout.buffer.write(payload)
            sys.stdout.buffer.flush()
            if log:
                log.write(payload)
                log.flush()
    except KeyboardInterrupt:
        pass
    finally:
        if log:
            log.close()
    print(f"\nnetdebug: {datagrams} datagram(s) received", file=sys.stderr)


if __name__ == "__main__":
    main()
