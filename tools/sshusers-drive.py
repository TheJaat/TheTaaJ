#!/usr/bin/env python3
"""sshusers-drive.py - drives OpenSSH's `ssh -tt` on a pseudo-terminal of
this host into a user's shell on the machine's sshd (sshusers-test.sh,
sshd-4, K185 step 5):

    sshusers-drive.py TRANSCRIPT USER SSH-ARGUMENT...

ssh runs with TERM=vt220 on a terminal of 24 rows and 80 columns, and is
typed at, once a prompt ("> ") shows:

    pwd             the user's home, /home/USER
    echo $USER      USER (logind's environment)
    exit            the session ends

Everything ssh shows goes to TRANSCRIPT. Exit status: ssh's own if every
step saw what it waited for; 100 + the step otherwise (the transcript
says which)."""

import fcntl
import os
import pty
import select
import signal
import struct
import sys
import termios
import time

WAIT = float(os.environ.get("SSHUSERS_WAIT", "60"))


def main():
    transcript, user, ssh = sys.argv[1], sys.argv[2], sys.argv[3:]
    pid, master = pty.fork()
    if pid == 0:
        fcntl.ioctl(0, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
        os.environ["TERM"] = "vt220"
        os.execvp(ssh[0], ssh)
    seen = bytearray()
    out = open(transcript, "wb")

    def note(text):
        out.write(b"\n[sshusers-drive] " + text.encode() + b"\n")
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

    def expect_after(keys, want, step):
        mark = len(seen)
        if keys:
            os.write(master, keys)
        end = time.monotonic() + WAIT
        while time.monotonic() < end:
            if want in seen[mark:]:
                return
            read_for(0.2)
        note(f"step {step}: typed {keys!r}, did not see {want!r}")
        os.kill(pid, signal.SIGTERM)
        sys.exit(100 + step)

    home = f"/home/{user}".encode()
    expect_after(b"", b"> ", 1)
    note("prompt seen")
    expect_after(b"pwd\r", home + b"\r\n", 2)
    expect_after(b"echo $USER\r", user.encode() + b"\r\n", 3)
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
    note("step 4: ssh did not end after exit")
    os.kill(pid, signal.SIGTERM)
    sys.exit(104)


main()
