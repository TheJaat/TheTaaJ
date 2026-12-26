#!/usr/bin/env python3
"""keys-test.py SC WORK - PDCursesMod's VT key reader (ports/pdcurses,
03-key-reader.patch) under what a terminal can send, through sc built for
the host (make sc-host: the narrow build, its asserts on, as on TheTaaJ):

  - a control sequence bound to no key, longer than the reader's 15
    bytes (it wrote past a 15-byte buffer on the stack: an assert in this
    build, a stack overrun under NDEBUG);
  - a burst of Ctrl+Shift+Right ("ESC [ 1 ; 6 C", unknown to PDCursesMod
    before), queued in one read;
  - malformed SGR mouse reports ("ESC [ < 12;34 M": two numbers, not
    three, which left x and y unset) and broken UTF-8.

Then sc is told to quit (q) and must end with 0, not by a signal, and the
cell typed after it all must be in the saved file. WORK is a directory
to work in (emptied first). Exit status 1 with what failed."""
import fcntl
import os
import pty
import select
import shutil
import struct
import sys
import termios
import time


def fail(message):
    print(f"FAIL: keys-test: {message}")
    sys.exit(1)


def main():
    exe, work = sys.argv[1:3]
    shutil.rmtree(work, ignore_errors=True)
    os.makedirs(work)
    sheet = os.path.join(work, "keys.sc")
    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(work)
        environment = {"TERM": "xterm", "PATH": "/usr/bin:/bin"}
        if "ASAN_OPTIONS" in os.environ:   # an ASan build's checking
            environment["ASAN_OPTIONS"] = os.environ["ASAN_OPTIONS"]
        os.execve(exe, [exe, "keys.sc"], environment)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
    screen = bytearray()

    def read_for(seconds):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            ready, _, _ = select.select([fd], [], [], 0.05)
            if ready:
                try:
                    data = os.read(fd, 65536)
                except OSError:
                    return
                if not data:
                    return
                screen.extend(data)

    read_for(1.5)
    hostile = [
        # 15 bytes after the Escape that are no key and never end: the
        # reader stops at 15 and drops them; the Ctrl+L after is sc's
        # redraw. (A longer one's rest would be typed: a "q" in it would
        # quit sc.)
        b"\x1b[" + b"1;" * 7 + b"\x0c",
        b"\x1b[" + b"9" * 40, b"\x1b",            # the rest typed, cancelled
        b"\x1b[1;6C" * 8,                          # a burst, one read
        # SGR mouse reports long enough to be taken as one (over 6
        # bytes, "M" last) with two numbers, not three: x and y unset.
        b"\x1b[<12;34M", b"\x1b[<1;22;M", b"\x1b[<1M",
        b"\xc3(", b"\xe2\x82(", b"\xf0\x9f\x98(",  # broken UTF-8
        b"\x1b\x00",                               # Escape, Ctrl+Space: read
                                                   # past an array before
        b"\x1bOz", b"\x1b[<0;-5;3M",               # an unbound SS3; a mouse
                                                   # report off the screen
        b"\x1b",                                   # Escape alone: sc's cancel
    ]
    for keys in hostile:
        os.write(fd, keys)
        read_for(0.3)
    try:
        if os.waitpid(pid, os.WNOHANG) != (0, 0):
            fail("sc ended while it read the keys")
    except ChildProcessError:
        fail("sc ended while it read the keys")
    # Afterwards a cell typed and saved: the reader is still in step.
    for keys in (b"\x0c", b"g", b"a1\n", b"=", b"42\n", b"P", b"\n", b"q"):
        os.write(fd, keys)
        read_for(0.4)
    read_for(2)
    _, status = os.waitpid(pid, 0)
    os.close(fd)
    if os.WIFSIGNALED(status):
        fail(f"sc was ended by signal {os.WTERMSIG(status)}")
    if os.WEXITSTATUS(status) != 0:
        fail(f"sc exited with {os.WEXITSTATUS(status)}")
    saved = open(sheet).read() if os.path.exists(sheet) else ""
    if "let A1 = 42" not in saved:
        fail(f"the cell typed afterwards was not saved: {saved!r}")
    print("keys-test: overlong and unknown sequences, a Ctrl+Shift burst, malformed mouse reports and "
          "broken UTF-8 read; sc kept going and saved what came after")


main()
