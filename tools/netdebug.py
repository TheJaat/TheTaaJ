#!/usr/bin/env python3
"""netdebug.py - the host's end of TheTaaJ's debugging over the network (K225).

A TheTaaJ booted with `netdebug=OURS,HOST[:PORT]` on its command line sends
its kernel log, and its last words when it stops, as UDP datagrams from port
6666 to HOST:PORT. This prints them as they come, and keeps them in a file.

    tools/netdebug.py [--port 6666] [--log FILE] [--ready FILE] [--seconds N]
                      [--kernel ADDRESS[:PORT] (--gdb-socket PATH | --gdb TCP_PORT)
                       (--token-file FILE | --insecure)]

  --port        the UDP port to listen on (the option's PORT; 6666 if none)
  --log         also append everything received to FILE
  --ready       write FILE once listening (for tests: the port is bound)
  --seconds     stop after N seconds (default: never)
  --kernel      for a kernel built with gdb-stub: its address, whose UDP port
                6667 takes gdb's datagrams
  --gdb-socket  listen for gdb on a Unix socket at PATH, readable and
                writable by this user only (0600): `target remote | nc -U PATH`
                in gdb
  --gdb         listen for gdb on 127.0.0.1:TCP_PORT instead; whoever connects
                must first send the line "taaj-gdb-token:HEX" with the kernel's
                token (a scripted client can, gdb itself cannot: use
                --gdb-socket for gdb)
  --token-file  the file holding the kernel's netdebug=...,token=HEX (its 32
                to 64 hex digits; a warning if its group or others may read
                it); or the environment's TAAJ_GDB_TOKEN. Never on this
                command line, which every user of the machine can read
  --insecure    the kernel was booted with netdebug=...,insecure: gdb's bytes
                go as they are, and anyone on the network may speak for gdb.
                Only with --gdb-socket

gdb's session with a token (k225-rest-2's third review): the token never goes
on the wire. This end says hello with a random nonce; the kernel answers with
one of its own; this end proves it has the token with
HMAC-SHA256(token, kernel's nonce || this end's || "taaj-gdb"). Every datagram after, both
ways, is "D", an 8-byte sequence number and the first 16 bytes of
HMAC-SHA256(key, kernel's nonce || direction || number || payload), where key
is HMAC-SHA256(token, "taaj-gdb-session" || kernel's nonce || this end's), and
direction is "h" from here, "k" from the kernel. The kernel drops a datagram
whose tag is wrong or whose number is not above the last; so does this end.
An empty datagram goes each minute to keep the session: the kernel ends it
after five quiet minutes. Each gdb connection begins a new session; one at
a time - a second, while one is open, is closed, unless the open one is a TCP
client that has not given the token yet (it has 3 seconds to): that one goes. Authenticated, not
encrypted: what gdb reads of the kernel's memory crosses the network in the
clear.

The boot's first lines - what the kernel said before its card was up, from its
first line on - come first, once the kernel has found this host, each begun
with "[late] " (k225-netdebug-1): they were kept in the kernel's memory and
were not sent when said. If the kernel had more of them than it keeps, one
late line in their middle says how many bytes were lost there.

Run it on the machine named HOST, on the same network as the PC: there is no
router in between (the kernel asks for HOST's MAC by ARP). Under QEMU's user
network (`-netdev user`), HOST is 10.0.2.2 and the datagrams arrive here on
127.0.0.1:PORT; the kernel's gdb port is forwarded
(hostfwd=udp:127.0.0.1:H-:6667, then --kernel 127.0.0.1:H).
"""

import argparse
import hashlib
import hmac
import os
import secrets
import select
import signal
import socket
import stat
import sys
import time

HELLO, CHALLENGE, ANSWER, DATA = b"H", b"C", b"A", b"D"
NONCE = 16
TAG = 16
HEADER = 1 + 8 + TAG
PAYLOAD_MAX = 1400
KEEP_EVERY = 60.0
HELLO_EVERY = 0.5
TOKEN_LINE = b"taaj-gdb-token:"
# A TCP client gives the token's line within this many seconds, or is
# closed (k225-rest-2's fifth review).
PROVE_WITHIN = 3.0


def address(text, port):
    host, _, given = text.partition(":")
    return (host, int(given) if given else port)


def read_token(path):
    """The token's bytes, from FILE or TAAJ_GDB_TOKEN; None if neither."""
    if path:
        with open(path) as given:
            # A token others may read is anyone's (k225-rest-2's fourth
            # review): said, not refused - the user decides.
            if os.fstat(given.fileno()).st_mode & 0o077:
                print(f"netdebug: warning: {path} may be read by its group or by others - chmod 600 it", file=sys.stderr)
            text = given.read().strip()
    else:
        text = os.environ.get("TAAJ_GDB_TOKEN", "").strip()
        if not text:
            return None
    if len(text) % 2 or not 32 <= len(text) <= 64:
        sys.exit("netdebug: the token is not 32 to 64 hex digits, an even number")
    try:
        return bytes.fromhex(text)
    except ValueError:
        sys.exit("netdebug: the token is not hex digits")


def mac(key, *parts):
    return hmac.new(key, b"".join(parts), hashlib.sha256).digest()


class Session:
    """One gdb connection's session with the kernel (module docs)."""

    def __init__(self, token):
        self.token = token
        self.nonce = secrets.token_bytes(NONCE)
        self.kernel = None
        self.key = None
        self.on = False
        self.sent = 0
        self.received = 0
        self.asked = 0.0
        self.last_sent = 0.0

    def hello(self, now):
        self.asked = now
        return HELLO + self.nonce

    def challenge(self, message):
        """The kernel's challenge: the answer, or None if not ours. Taken
        only until the session is on: one sent back later would start the
        numbers again, and let the kernel's old datagrams pass twice."""
        if self.on or len(message) != 1 + 2 * NONCE or message[1:1 + NONCE] != self.nonce:
            return None
        self.kernel = message[1 + NONCE:]
        self.key = mac(self.token, b"taaj-gdb-session", self.kernel, self.nonce)
        self.sent = self.received = 0
        # Both nonces (k225-rest-2's fourth review): a challenge to a hello
        # whose nonce was changed on the way gets an answer that fails.
        return ANSWER + self.kernel + mac(self.token, self.kernel, self.nonce, b"taaj-gdb")

    def data(self, payload, now):
        self.sent += 1
        self.last_sent = now
        number = self.sent.to_bytes(8, "big")
        return DATA + number + mac(self.key, self.kernel, b"h", number, payload)[:TAG] + payload

    def read(self, message):
        """A kernel datagram's payload if its number is new and its tag good;
        None otherwise. The first good one puts the session on."""
        if self.key is None or len(message) < HEADER or message[:1] != DATA:
            return None
        number = int.from_bytes(message[1:9], "big")
        payload = message[HEADER:]
        if number <= self.received or not hmac.compare_digest(message[9:HEADER], mac(self.key, self.kernel, b"k", message[1:9], payload)[:TAG]):
            return None
        self.received = number
        self.on = True
        return payload


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[1])
    parser.add_argument("--port", type=int, default=6666)
    parser.add_argument("--log")
    parser.add_argument("--ready")
    parser.add_argument("--seconds", type=float)
    parser.add_argument("--gdb", type=int)
    parser.add_argument("--gdb-socket")
    parser.add_argument("--kernel")
    parser.add_argument("--token-file")
    parser.add_argument("--insecure", action="store_true")
    options = parser.parse_args()
    gdb_wanted = options.gdb is not None or bool(options.gdb_socket)
    if options.gdb is not None and options.gdb_socket:
        parser.error("--gdb or --gdb-socket, not both")
    token = read_token(options.token_file) if gdb_wanted else None
    if gdb_wanted:
        if not options.kernel:
            parser.error("gdb needs --kernel ADDRESS[:PORT]")
        if token is None and not options.insecure:
            parser.error("gdb needs the kernel's token (--token-file FILE or TAAJ_GDB_TOKEN), or --insecure")
        if token is not None and options.insecure:
            parser.error("a token or --insecure, not both")
        if options.insecure and options.gdb is not None:
            parser.error("--insecure only with --gdb-socket: with no token, anyone who reached a TCP port would be gdb")

    # Stopped by a test's kill (SIGTERM) as by Ctrl-C: the socket is
    # removed and the last line, with the sessions counted, still said.
    def stop(signum, frame):
        raise KeyboardInterrupt
    signal.signal(signal.SIGTERM, stop)
    listener = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    listener.bind(("0.0.0.0", options.port))
    gdb_server = gdb_udp = gdb_client = None
    if gdb_wanted:
        kernel = address(options.kernel, 6667)
        if options.gdb_socket:
            gdb_server = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            if os.path.lexists(options.gdb_socket) and stat.S_ISSOCK(os.lstat(options.gdb_socket).st_mode):
                os.unlink(options.gdb_socket)
            # Made 0600 from the start: no moment when another user may
            # connect.
            old = os.umask(0o177)
            try:
                gdb_server.bind(options.gdb_socket)
            finally:
                os.umask(old)
            os.chmod(options.gdb_socket, 0o600)
        else:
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
    counts = {"datagrams": 0, "late": 0, "out": 0, "in": 0, "refused": 0, "sessions": 0}
    state = {"client": None, "session": None, "unproven": None, "since": 0.0, "waiting": b""}

    def send_kernel(message):
        try:
            gdb_udp.send(message)
        except ConnectionRefusedError:
            pass

    def drop_client():
        if state["client"] is not None:
            state["client"].close()
        state.update(client=None, session=None, unproven=None, waiting=b"")

    def begin(now):
        state["session"] = Session(token)
        counts["sessions"] += 1
        send_kernel(state["session"].hello(now))

    try:
        while True:
            now = time.monotonic()
            session = state["session"]
            timeout = 1.0 if gdb_wanted else None
            if session is not None and not session.on:
                timeout = HELLO_EVERY
            if state["unproven"] is not None:
                timeout = max(0.0, min(timeout or PROVE_WITHIN, state["since"] + PROVE_WITHIN - now))
            if end is not None:
                left = end - now
                if left <= 0:
                    break
                timeout = left if timeout is None else min(timeout, left)
            sockets = [listener] + [s for s in (gdb_server, gdb_udp, state["client"]) if s is not None]
            readable, _, _ = select.select(sockets, [], [], timeout)
            now = time.monotonic()
            # A TCP client that has not given the token in time: closed,
            # so it cannot hold the one place for ever.
            if state["unproven"] is not None and now - state["since"] >= PROVE_WITHIN:
                print("netdebug: a TCP client gave no token in time: closed", file=sys.stderr)
                drop_client()
            # The session: hello again until the kernel's first good
            # datagram; an empty one each minute after.
            if session is not None:
                if not session.on and now - session.asked >= HELLO_EVERY:
                    send_kernel(session.hello(now))
                elif session.on and now - session.last_sent >= KEEP_EVERY:
                    send_kernel(session.data(b"", now))
            for ready in readable:
                client = state["client"]
                if ready is listener:
                    payload, _ = listener.recvfrom(65536)
                    counts["datagrams"] += 1
                    counts["late"] += payload.count(b"\n[late] ") + payload.startswith(b"[late] ")
                    sys.stdout.buffer.write(payload)
                    sys.stdout.buffer.flush()
                    if log:
                        log.write(payload)
                        log.flush()
                elif ready is gdb_server:
                    # One gdb at a time (k225-rest-2's fourth review): a
                    # second connection is closed, and the live one kept.
                    # Unless the live one has not given the token yet (fifth
                    # review): then it goes, and the new one may try.
                    if state["client"] is not None and state["unproven"] is not None:
                        print("netdebug: a TCP client that gave no token yet: closed for the next", file=sys.stderr)
                        drop_client()
                    if state["client"] is not None:
                        second, _ = gdb_server.accept()
                        second.close()
                        print("netdebug: a second gdb connection while one is open: closed", file=sys.stderr)
                        continue
                    state["client"], _ = gdb_server.accept()
                    if options.gdb is not None:
                        state["unproven"] = b""
                        state["since"] = now
                    elif token is not None:
                        begin(now)
                elif ready is client:
                    data = client.recv(PAYLOAD_MAX - HEADER)
                    if not data:
                        drop_client()
                        continue
                    if state["unproven"] is not None:
                        # A TCP client: the token's line first.
                        unproven = state["unproven"] + data
                        state["unproven"] = unproven
                        if b"\n" not in unproven:
                            if len(unproven) > 200:
                                drop_client()
                            continue
                        line, _, data = unproven.partition(b"\n")
                        given = line[len(TOKEN_LINE):].strip().lower() if line.startswith(TOKEN_LINE) else b""
                        if not hmac.compare_digest(given, token.hex().encode()):
                            print("netdebug: a TCP client without the token: closed", file=sys.stderr)
                            drop_client()
                            continue
                        state["unproven"] = None
                        begin(now)
                        if not data:
                            continue
                    counts["out"] += len(data)
                    session = state["session"]
                    if session is None:
                        send_kernel(data)  # --insecure: as they are
                    elif not session.on:
                        state["waiting"] += data
                    else:
                        send_kernel(session.data(data, now))
                elif ready is gdb_udp:
                    try:
                        message = gdb_udp.recv(65536)
                    except ConnectionRefusedError:
                        continue
                    if client is None:
                        continue
                    if token is None:
                        counts["in"] += len(message)
                        client.sendall(message)
                        continue
                    session = state["session"]
                    if session is None:
                        continue
                    if message[:1] == CHALLENGE:
                        answer = session.challenge(message)
                        if answer is not None:
                            send_kernel(answer)
                        continue
                    was_on = session.on
                    payload = session.read(message)
                    if payload is None:
                        counts["refused"] += 1
                        continue
                    if not was_on:
                        # The kernel's word: the session is on; gdb's
                        # bytes so far go now.
                        waiting = state["waiting"]
                        for at in range(0, len(waiting), PAYLOAD_MAX - HEADER):
                            send_kernel(session.data(waiting[at:at + PAYLOAD_MAX - HEADER], now))
                        state["waiting"] = b""
                    counts["in"] += len(payload)
                    if payload:
                        client.sendall(payload)
    except KeyboardInterrupt:
        pass
    finally:
        if log:
            log.close()
        if options.gdb_socket and gdb_server is not None:
            try:
                os.unlink(options.gdb_socket)
            except OSError:
                pass
    said = f"gdb: {counts['out']} bytes sent, {counts['in']} received"
    if token is not None:
        said += f", {counts['sessions']} session(s), {counts['refused']} datagram(s) refused"
    print(f"\nnetdebug: {counts['datagrams']} datagram(s) of log received, about {counts['late']} of the boot's first lines sent late; {said}", file=sys.stderr)


if __name__ == "__main__":
    main()
