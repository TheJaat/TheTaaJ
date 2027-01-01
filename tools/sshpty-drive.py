#!/usr/bin/env python3
"""sshpty-drive.py - drives OpenSSH's `ssh -tt` on a pseudo-terminal of
this host, as a person at a terminal would (sshpty-test.sh, sshd-3):

    sshpty-drive.py TRANSCRIPT SSH-ARGUMENT...

ssh runs with TERM=vt220 on a terminal of 30 rows and 100 columns, and
is typed at:

    stty size              30 100
    echo $TERM             vt220 (the client's, through pty-req)
    (resized to 40 x 120)  ssh sends window-change
    stty size              40 120
    forever sleep, Ctrl+C  stopped, and the prompt again
    exit                   the session ends

Everything ssh shows goes to TRANSCRIPT. Exit status: ssh's own if
every step saw what it waited for; 100 + the step otherwise (the
transcript says which)."""

import fcntl
import os
import pty
import select
import signal
import struct
import sys
import termios
import time

PROMPT = b"taaj:/> "
# Each step's wait: TCG (AArch64) answers slowly.
WAIT = float(os.environ.get("SSHPTY_WAIT", "60"))


def winsize(fd, rows, columns):
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", rows, columns, 0, 0))


def main():
    transcript, ssh = sys.argv[1], sys.argv[2:]
    pid, master = pty.fork()
    if pid == 0:
        # The child: its terminal's size before ssh reads it.
        winsize(0, 30, 100)
        os.environ["TERM"] = "vt220"
        os.execvp(ssh[0], ssh)
    seen = bytearray()
    out = open(transcript, "wb")

    def note(text):
        out.write(b"\n[sshpty-drive] " + text.encode() + b"\n")
        out.flush()

    def read_for(seconds):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            ready, _, _ = select.select([master], [], [], max(0.0, end - time.monotonic()))
            if not ready:
                return
            try:
                data = os.read(master, 4096)
            except OSError:
                return
            if not data:
                return
            seen.extend(data)
            out.write(data)
            out.flush()

    def wait_for(want, step):
        start = len(seen)
        end = time.monotonic() + WAIT
        while time.monotonic() < end:
            if want in seen[start:]:
                return start + seen[start:].index(want) + len(want)
            read_for(0.2)
        note(f"step {step}: did not see {want!r}")
        os.kill(pid, signal.SIGTERM)
        sys.exit(100 + step)

    def expect_after(keys, want, step):
        # What comes after the keys typed, from where the output stood.
        mark = len(seen)
        os.write(master, keys)
        end = time.monotonic() + WAIT
        while time.monotonic() < end:
            if want in seen[mark:]:
                return
            read_for(0.2)
        note(f"step {step}: typed {keys!r}, did not see {want!r}")
        os.kill(pid, signal.SIGTERM)
        sys.exit(100 + step)

    wait_for(PROMPT, 1)
    note("prompt seen")
    expect_after(b"stty size\r", b"30 100\r\n" + PROMPT, 2)
    expect_after(b"echo $TERM\r", b"vt220\r\n" + PROMPT, 3)
    winsize(master, 40, 120)
    # The terminal's foreground (ssh) is sent SIGWINCH by the kernel on
    # the size's change; ssh then sends window-change. A moment for it.
    read_for(1.0)
    expect_after(b"stty size\r", b"40 120\r\n" + PROMPT, 4)
    expect_after(b"forever sleep\r", b"forever: sleep until stopped", 5)
    expect_after(b"\x03", PROMPT, 6)
    note("ctrl+c gave the prompt back")
    os.write(master, b"exit\r")
    end = time.monotonic() + WAIT
    while time.monotonic() < end:
        done, status = os.waitpid(pid, os.WNOHANG)
        if done:
            read_for(0.5)
            code = os.waitstatus_to_exitcode(status)
            note(f"ssh ended: {code}")
            sys.exit(code if code >= 0 else 99)
        read_for(0.2)
    note("step 7: ssh did not end after exit")
    os.kill(pid, signal.SIGTERM)
    sys.exit(107)


main()
