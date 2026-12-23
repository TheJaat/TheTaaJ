#!/usr/bin/env python3
"""sshusers-drive.py - drives OpenSSH's `ssh -tt` on a pseudo-terminal of
this host into a user's shell on the machine's sshd (sshusers-test.sh,
sshd-4, K185 step 5; sshkeys-test.sh, sshd-k7):

    sshusers-drive.py TRANSCRIPT USER [--password WRONG RIGHT]
                      [--read FILE WORDS] SSH-ARGUMENT...

ssh runs with TERM=vt220 on a terminal of 24 rows and 80 columns.

With --password (logind-2: the user's files locked, their password asked
on the session's terminal before the shell starts): "Password for
USER's files: " awaited, WRONG typed, "Wrong password." and the question
again awaited, then - after keyd's wait after a wrong password - RIGHT.
Neither may show on the terminal (no echo).

Then, once a prompt ("> ") shows, typed:

    pwd             the user's home, /home/USER
    echo $USER      USER (logind's environment)
    cat FILE        WORDS (with --read: a file in the home, sealed with
                    the user's own key on a disk with per-user keys)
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
    transcript, user, rest = sys.argv[1], sys.argv[2], sys.argv[3:]
    password = read = None
    while rest and rest[0] in ("--password", "--read"):
        if len(rest) < 3:
            sys.exit(f"sshusers-drive: {rest[0]} takes two words")
        if rest[0] == "--password":
            password = (rest[1].encode(), rest[2].encode())
        else:
            read = (rest[1].encode(), rest[2].encode())
        rest = rest[3:]
    ssh = rest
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

    def expect_after(keys, want, step, mark=None):
        """Types KEYS, then waits for WANT in what came after - after
        MARK if given (something that may have come already)."""
        if mark is None:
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
    if password:
        wrong, right = password
        asked = f"Password for {user}'s files: ".encode()
        expect_after(b"", asked, 5)
        note("password asked")
        mark = len(seen)
        expect_after(wrong + b"\r", b"Wrong password.", 6)
        # The question again, which may have come with the refusal.
        expect_after(b"", asked, 7, seen.index(b"Wrong password.", mark))
        # keyd refuses a try within a second of a wrong one ("too soon
        # after a wrong password"), which would spend a try.
        time.sleep(2)
        expect_after(right + b"\r", b"> ", 8)
        if wrong in seen or right in seen:
            note("step 9: a password typed showed on the terminal")
            os.kill(pid, signal.SIGTERM)
            sys.exit(109)
    else:
        expect_after(b"", b"> ", 1)
    note("prompt seen")
    expect_after(b"pwd\r", home + b"\r\n", 2)
    expect_after(b"echo $USER\r", user.encode() + b"\r\n", 3)
    if read:
        name, words = read
        expect_after(b"cat " + name + b"\r", words + b"\r\n", 10)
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
