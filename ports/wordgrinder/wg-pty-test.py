#!/usr/bin/env python3
"""wg-pty-test.py WORDGRINDER LETTER WORK - WordGrinder's terminal side
on the host (ports/wordgrinder, office-wg-1): the host's build (make
wordgrinder-host: the same sources, patches and PDCurses as TheTaaJ's)
driven through a pty with the bytes TheTaaJ's terminal sends, which a
Linux terminal does not:

  - Enter as "\\n" (Ctrl+J), never "\\r" (patches/01: taken as Return);
  - Ctrl+arrows and Ctrl+PgUp/PgDn as xterm's "ESC [ 1 ; 5 C" and
    "ESC [ 6 ; 5 ~", which PDCurses reads as CTL_RIGHT and CTL_PGDN
    (patches/01: named "^RIGHT", "^PGDN" as ncurses's would be);

  - Ctrl+Shift+Right, "ESC [ 1 ; 6 C", three queued in one read
    (ports/pdcurses's 03 patch, patches/01: "S^RIGHT", a selection);
  - sequences bound to no key (CSI and SS3) and the Linux console's
    F1-F5 ("ESC [ [ A", whose "ESC [ [" starts a key: not to be cut
    there, its letter typed), with a key after them in the same read,
    and one longer than PDCurses's 15-byte reader (it overran a stack
    buffer: ports/pdcurses's 03);
  - Esc and F in one read, as Alt+F (patches/01: Escape, then F - the
    File menu);

then saved (Ctrl+S) and quit (Ctrl+Q). Checked: the document saved
says what the keys did, and the bold word was drawn bold (patches/01:
PDC_set_bold; PDCurses's VT port drew bold as a brighter default
colour, which is none). No HOME is given, as TheTaaJ's console shell
gives none (patches/02).

LETTER is ports/wordgrinder/letter.txt; WORK a directory to work in
(emptied first). Exit status 1 with what failed."""
import os
import pty
import select
import shutil
import struct
import subprocess
import sys
import termios
import fcntl
import time

ENTER = b"\n"
CTRL_B, CTRL_O, CTRL_S, CTRL_Q = b"\x02", b"\x0f", b"\x13", b"\x11"
CTRL_RIGHT = b"\x1b[1;5C"
CTRL_PGUP, CTRL_PGDN = b"\x1b[5;5~", b"\x1b[6;5~"
CTRL_SHIFT_RIGHT = b"\x1b[1;6C"
HOME, END = b"\x1b[H", b"\x1b[F"
ESC = b"\x1b"
BOLD_ON = b"\x1b[1m"
REVERSE_ON = b"\x1b[7m"


def fail(message):
    print(f"FAIL: wg-pty-test: {message}")
    sys.exit(1)


def main():
    exe, letter, work = sys.argv[1:4]
    shutil.rmtree(work, ignore_errors=True)
    os.makedirs(work)
    document = os.path.join(work, "letter.wg")
    environment = {key: value for key, value in os.environ.items() if key != "HOME"}
    environment["TERM"] = "xterm"
    made = subprocess.run([exe, "-c", letter, document], env=environment, stdin=subprocess.DEVNULL,
                          capture_output=True, timeout=60)
    if made.returncode != 0:
        fail(f"wordgrinder -c letter.txt letter.wg: exit {made.returncode}: {made.stderr.decode(errors='replace')}")

    pid, fd = pty.fork()
    if pid == 0:
        os.chdir(work)
        os.execve(exe, [exe, "letter.wg"], environment)
    fcntl.ioctl(fd, termios.TIOCSWINSZ, struct.pack("HHHH", 24, 80, 0, 0))
    screen = bytearray()

    def read_for(seconds, until=None):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            if until is not None and until in screen:
                return True
            ready, _, _ = select.select([fd], [], [], 0.05)
            if ready:
                try:
                    data = os.read(fd, 65536)
                except OSError:
                    return False
                if not data:
                    return False
                screen.extend(data)
        return until is None or until in screen

    if not read_for(20, b"Welcome to WordGrinder!"):
        fail("WordGrinder's screen was not drawn")
    steps = [
        CTRL_PGDN, b" Last.",            # to the document's end
        ENTER, CTRL_B, b"Bold", CTRL_O,  # a new paragraph, its word bold
        CTRL_PGUP, CTRL_RIGHT, b"big ",  # to the start, a word on
        CTRL_PGDN, ENTER, b"one two three four", HOME,
        CTRL_SHIFT_RIGHT * 3, b"3 ",     # three Ctrl+Shift+Rights queued
                                         # in one read: "one two three "
                                         # selected, typed over
        END, b"\x1b[1;7C\x1bOz"           # sequences bound to no key (CSI,
            b"\x1b[[A\x1b[[B\x1b[[C"       # SS3), the Linux console's F1-F5
            b"\x1b[[D\x1b[[E\x1b\x00!",      # ("ESC [ [ A": unbound here, and
                                         # not to be typed as letters),
                                         # Escape and a NUL (Ctrl+Space),
                                         # a key after them in one read
        ENTER, b"\x1b[1;2;3;4;5;6;7;8;9q", b" END",
                                         # one longer than the reader's
                                         # 15 bytes: overran its buffer
    ]
    for keys in steps:
        os.write(fd, keys)
        read_for(0.3)
    if not read_for(2, None) or os.waitpid(pid, os.WNOHANG) != (0, 0):
        fail("WordGrinder ended while it read the keys (the key reader)")
    # Esc and F in one read - Alt+F, or Esc then F typed quickly: the
    # menu, then its File menu ("Save document set" is in it alone).
    before = len(screen)
    os.write(fd, ESC + b"f")
    if not read_for(10, b"Save document set") or b"Save document set" not in screen[before:]:
        fail("Esc and F in one read did not open the File menu")
    for keys in (ESC, ESC, ESC):
        os.write(fd, keys)
        read_for(0.5)
    os.write(fd, CTRL_S)
    if not read_for(20, b"Save succeeded."):
        fail("Ctrl+S did not save")
    os.write(fd, CTRL_Q)
    read_for(5)
    try:
        _, status = os.waitpid(pid, 0)
    except ChildProcessError:
        status = None
    os.close(fd)
    open(os.path.join(work, "screen"), "wb").write(screen)  # for a failure's reader
    if status != 0:
        fail(f"WordGrinder did not quit with 0 (status {status})")

    saved = open(document, "rb").read().decode("utf-8", errors="replace")
    # Ctrl+P (16) marks plain text where a style ends; the words typed
    # after Ctrl+O carry one ("big \x10letter"), which says nothing here.
    paragraphs = saved[saved.index("\n#2\n") + 4:].replace("\x10", "").splitlines() if "\n#2\n" in saved else []
    wanted = {
        "P A big letter": "Ctrl+PgUp, Ctrl+Right: the word typed after the first word",
        "P The second paragraph. Last.": "Ctrl+PgDn: the text typed at the document's end",
        "P \x18Bold": "Enter as \\n, then Ctrl+B: a new paragraph with a bold word",
        "P 3 four!": "Ctrl+Shift+Right three times in one read (a selection typed over), "
                     "then a key after an unknown sequence in the same read",
    }
    for line, what in wanted.items():
        if not any(paragraph.startswith(line) for paragraph in paragraphs):
            fail(f"{what}: no line {line!r} in the document saved: {paragraphs!r}")
    # The overlong sequence: its first 15 bytes dropped, the rest typed
    # (the reader cannot know where an unbounded one ends); what follows
    # is there.
    if not any(paragraph.startswith("P ") and paragraph.endswith(" END") for paragraph in paragraphs):
        fail(f"the text typed after an overlong sequence is not in the document: {paragraphs!r}")
    # The bold word drawn bold (patches/01: PDC_set_bold), and the
    # status bar inverse.
    if BOLD_ON not in screen:
        fail("the bold word was not drawn bold (no ESC [ 1 m)")
    if REVERSE_ON not in screen:
        fail("nothing was drawn inverse (no ESC [ 7 m)")
    if b"KEY_UNKNOWN" in screen:
        fail("a key was not known to WordGrinder")
    print("wg-pty-test: Enter as \\n, Ctrl+arrows, Ctrl+PgUp/PgDn, a Ctrl+Shift burst, unknown and overlong "
          "sequences, Esc-F to the File menu, bold typed and drawn, saved: as on TheTaaJ")


main()
