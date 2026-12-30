"""taajmachine.py - one TheTaaJ PC in QEMU, driven from the host: booted,
typed at, read, and switched off - or its power cut. For the long runs
(soak.py, K213) and the random faults (faults.py, K214), which need what
the boot tests' qemu-boot.sh does once, done again and again in one
boot: type a line, wait until the shell has run it, read what it said.

It types as qemu-boot.sh does: each key's downs and ups in one QMP
`input-send-event` (journal entry 250: separate ones repeat under
load), and knows a line has run by the shell's `[shell] ran "TEXT"`
(typed_line.py; entry 109). What programs print reaches the serial log
too, so a line's output is the log between its `[shell] line:` and its
`[shell] ran`.

Boots share the host with the boot tests: each one holds
/tmp/taaj-test64.lock (`lock=`) from QEMU's start to its end, as the
tests' runs are wrapped in `flock` by whoever starts them.
"""
import fcntl
import json
import os
import re
import socket
import subprocess
import time

# The QEMU key names of a US keyboard, as key-names.py (next to the
# kernel's boot scripts) gives them.
SHIFTED = {'!': '1', '@': '2', '#': '3', '$': '4', '%': '5', '^': '6', '&': '7', '*': '8', '(': '9', ')': '0',
           '_': 'minus', '+': 'equal', '{': 'bracket_left', '}': 'bracket_right', '|': 'backslash',
           ':': 'semicolon', '"': 'apostrophe', '<': 'comma', '>': 'dot', '?': 'slash', '~': 'grave_accent'}
PLAIN = {' ': 'spc', '-': 'minus', '=': 'equal', '[': 'bracket_left', ']': 'bracket_right', '\\': 'backslash',
         ';': 'semicolon', "'": 'apostrophe', ',': 'comma', '.': 'dot', '/': 'slash', '`': 'grave_accent'}

KEYBOARD_READY = b"[kbd] PS/2 keyboard ready"
SHELL_READY = b"[shell] ready"
# The end of a machine: what qemu-boot.sh stops at, less the idle line.
DEAD = re.compile(rb"KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED")


def key_names(text):
    """The key names that type `text` - ASCII only."""
    keys = []
    for ch in text:
        if ch.isascii() and (ch.isdigit() or ch.islower()):
            keys.append(ch)
        elif ch.isascii() and ch.isupper():
            keys.append("shift-" + ch.lower())
        elif ch in SHIFTED:
            keys.append("shift-" + SHIFTED[ch])
        elif ch in PLAIN:
            keys.append(PLAIN[ch])
        else:
            raise ValueError(f"no key for {ch!r}")
    return keys


def ran_line(text):
    """What the shell logs once it has run `text` (typed_line.py)."""
    quoted = text.encode().replace(b"\\", b"\\\\").replace(b'"', b'\\"')
    return b'[shell] ran "' + quoted + b'"'


def entered_line(text):
    quoted = text.encode().replace(b"\\", b"\\\\").replace(b'"', b'\\"')
    return b'[shell] line: "' + quoted + b'"'


class Stall(Exception):
    """A line typed was not run in time, or the machine stopped."""


class Machine:
    """One boot. `disk`: the raw image attached as its virtio disk."""

    def __init__(self, iso, disk, log, memory="512M", smp=2, accel=None, lock=None, extra=(), drive=None):
        # `drive`: QEMU's -drive for the disk, if not the file `disk` itself
        # (wcache.py's disk with a write cache, K214).
        self.iso, self.disk, self.log = iso, disk, log
        self.drive = drive or f"file={disk},format=raw,if=none,cache=unsafe,id=disk0"
        self.memory, self.smp = memory, smp
        self.accel = accel or os.environ.get("TAAJ_ACCEL") or ("kvm" if os.access("/dev/kvm", os.R_OK | os.W_OK) else "tcg")
        self.lock_path, self.extra = lock, list(extra)
        self.qemu = None
        self.qmp = None
        self.lock = None
        self.started = None

    # ---- the machine --------------------------------------------------

    def start(self, ready_seconds=180):
        """Boots, and waits until the shell is ready for keys. Stall if it
        is not within `ready_seconds`."""
        if self.lock_path:
            self.lock = open(self.lock_path, "a")
            fcntl.flock(self.lock, fcntl.LOCK_EX)
        for path in (self.log, self.log + ".qmp", self.log + ".monitor"):
            if os.path.exists(path):
                os.remove(path)
        open(self.log, "wb").close()
        self.looked = 0
        args = ["qemu-system-x86_64", "-accel", self.accel, "-m", self.memory, "-smp", str(self.smp),
                "-cdrom", self.iso, "-boot", "d", "-display", "none", "-no-reboot",
                "-serial", f"file:{self.log}",
                "-qmp", f"unix:{self.log}.qmp,server,nowait",
                "-monitor", f"unix:{self.log}.monitor,server,nowait",
                "-vga", "std", "-global", "VGA.xres=1024", "-global", "VGA.yres=768",
                "-drive", self.drive,
                "-device", "virtio-blk-pci,drive=disk0"] + self.extra
        self.qemu = subprocess.Popen(args, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=open(self.log + ".stderr", "wb"))
        self.started = time.monotonic()
        if not self.wait_for(KEYBOARD_READY, ready_seconds) or not self.wait_for(SHELL_READY, 60):
            raise Stall(f"no shell within {ready_seconds} s of the start")
        self._connect()
        # The shell's prompt comes a moment after its ready line.
        time.sleep(1.0)

    def _connect(self):
        for _ in range(50):
            try:
                self.qmp = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                self.qmp.connect(self.log + ".qmp")
                break
            except OSError:
                time.sleep(0.1)
        self.qmp_file = self.qmp.makefile("rwb")
        self.qmp_file.readline()  # the greeting
        self._qmp({"execute": "qmp_capabilities"})

    def _qmp(self, command):
        self.qmp_file.write(json.dumps(command).encode() + b"\n")
        self.qmp_file.flush()
        while True:
            line = self.qmp_file.readline()
            if not line:
                raise Stall("QEMU's QMP socket closed")
            reply = json.loads(line)
            if "return" in reply or "error" in reply:
                return reply

    def alive(self):
        return self.qemu is not None and self.qemu.poll() is None

    def cut_power(self):
        """The power cut: QEMU killed at once. What the guest wrote and
        QEMU passed on is in the image; nothing else is."""
        if self.alive():
            self.qemu.kill()
            self.qemu.wait()
        self._release()

    def stop(self):
        """Switched off (QEMU told to quit): for the end of a run."""
        if self.alive():
            # A machine that stalled before its shell has no QMP
            # connection yet (big-usb-fault-1: a reboot after a lying
            # disk cache): killed below instead.
            if getattr(self, "qmp_file", None) is not None:
                try:
                    self._qmp({"execute": "quit"})
                except (OSError, Stall, ValueError):
                    pass
            try:
                self.qemu.wait(timeout=10)
            except subprocess.TimeoutExpired:
                self.qemu.kill()
                self.qemu.wait()
        self._release()

    def _release(self):
        if self.qmp:
            try:
                self.qmp.close()
            except OSError:
                pass
            self.qmp = None
        if self.lock:
            fcntl.flock(self.lock, fcntl.LOCK_UN)
            self.lock.close()
            self.lock = None

    # ---- its serial log -------------------------------------------------

    def text(self):
        return self.since(0)

    def size(self):
        """How long the log is now: an offset for `since`."""
        return os.path.getsize(self.log)

    def since(self, offset):
        """The log after `offset`. What looks again and again looks from
        where it began (soak-faults-1): a day's log is 17 MiB and more,
        and reading it whole ten times a second kept a CPU of the host
        busy beside the machine being measured."""
        with open(self.log, "rb") as f:
            f.seek(offset)
            return f.read()

    def wait_for(self, what, seconds, since=0):
        """Until `what` (bytes) is in the log after offset `since`: True;
        False after `seconds`, or if QEMU ends."""
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            if what in self.since(since):
                return True
            if not self.alive():
                return False
            time.sleep(0.1)
        return False

    def dead(self):
        """What ended the machine, if something did: a panic, a fault, or
        QEMU gone."""
        # From a little before what was looked at last time: a line may
        # have been half written then.
        text = self.since(self.looked)
        self.looked += max(0, len(text) - 64)
        found = DEAD.search(text)
        if found:
            return found.group().decode()
        if not self.alive():
            return "QEMU ended"
        return None

    # ---- typing ---------------------------------------------------------

    def press(self, name):
        events = []
        names = name.split("-")
        for down in (True, False):
            for key in (names if down else reversed(names)):
                events.append({"type": "key", "data": {"down": down, "key": {"type": "qcode", "data": key}}})
        reply = self._qmp({"execute": "input-send-event", "arguments": {"events": events}})
        if "error" in reply:
            raise Stall(f"QEMU took no key {name}: {reply['error']}")

    def type_keys(self, keys):
        for key in keys:
            self.press(key)
            time.sleep(0.05)

    def type_line(self, line):
        """Types `line` and Enter, and waits for nothing: for a fault,
        which may take the shell's answer with it."""
        self.type_keys(key_names(line) + ["ret"])

    def run(self, line, seconds=60):
        """Types `line` and Enter, and waits until the shell has run it.
        Returns what was printed between the shell taking the line and
        running it (other services' lines among it). Stall if not run in
        `seconds`, or if the machine ended."""
        if not self.alive():
            raise Stall("the machine is not running")
        done = ran_line(line)
        start = self.size()
        self.type_keys(key_names(line) + ["ret"])
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            text = self.since(start)
            end = text.find(done)
            if end >= 0:
                begin = text.find(entered_line(line))
                return text[(begin if 0 <= begin < end else 0):end].replace(b"\r\n", b"\n")
            if self.dead():
                raise Stall(f"{self.dead()} while running {line!r}")
            time.sleep(0.1)
        raise Stall(f"{line!r} did not run in {seconds} s")

    def lose_disk(self):
        """The disk dies (disk-gone-1): its image taken from under QEMU's
        virtio disk, whose every request fails from then on. The machine
        goes on, as a PC does whose disk's cable came off."""
        reply = self._qmp({"execute": "human-monitor-command", "arguments": {"command-line": "drive_del disk0"}})
        if reply.get("return", "refused").strip():
            raise Stall(f"QEMU did not take the disk: {reply}")

    def registers(self):
        """Where each CPU is (`info registers -a`), for a stall's report."""
        try:
            reply = self._qmp({"execute": "human-monitor-command", "arguments": {"command-line": "info registers -a"}})
            lines = reply.get("return", "").splitlines()
            return "\n".join(l for l in lines if l.startswith(("CPU#", "RIP=", "RSP=", "CS =")))
        except (OSError, Stall, ValueError) as error:
            return f"(no registers: {error})"


# ---- what the info builtins say ------------------------------------------

def parse_mem(out):
    """`mem`: (MiB used, MiB free, kernel heap KiB used)."""
    m = re.search(rb"memory: (\d+) MiB used, (\d+) MiB free", out)
    h = re.search(rb"kernel heap: (\d+) KiB used", out)
    if not m or not h:
        return None
    return int(m.group(1)), int(m.group(2)), int(h.group(1))


def parse_ps(out):
    """`ps`: ({name: (pid, handles)} of the running processes, processes,
    threads, channels)."""
    running = {}
    for m in re.finditer(rb"^\s*(\d+)\s+(\S+)\s+running\s+\d+\.\d+ s\s+(\d+)\s*$", out, re.M):
        running.setdefault(m.group(2).decode(), []).append((int(m.group(1)), int(m.group(3))))
    t = re.search(rb"(\d+) processes, (\d+) threads, (\d+) channels", out)
    if not t:
        return None
    return running, int(t.group(1)), int(t.group(2)), int(t.group(3))


def parse_uptime(out):
    """`uptime`: seconds since the machine started."""
    m = re.search(rb"up (\d+)\.(\d\d) s", out)
    return int(m.group(1)) + int(m.group(2)) / 100 if m else None


# ---- killcheck's files (user/src/bin/killcheck.rs `contents`) -------------

KILLCHECK_SIZE = 8192


def killcheck_contents(name):
    number = int(re.search(r"[0-9]+$", name).group())
    data = bytearray(f"killcheck file {name}\n".encode())
    seed = (number * 2654435761) & 0xFFFFFFFF
    while len(data) < KILLCHECK_SIZE:
        at = len(data)
        data.append((((seed + at * 7) & 0xFFFFFFFF) >> 3) & 0xFF)
    return bytes(data)


def acked(text):
    """The files killcheck said were written and synced (committed). A
    name counts only with its line's end after it: the power cut can stop
    the console mid-line, and "killcheck: acked fe" - the start of fe91's
    line - named a file that never was (fs-bulk-1's faults64 run)."""
    return [m.decode() for m in re.findall(rb"killcheck: acked (\S+)(?=\s)", text)]


def check_image(tfstool, image, names):
    """After the machine is off: the volume clean (`tfstool fsck`), and
    every name in `names` exactly as killcheck wrote it. Returns a list
    of what is wrong (empty: all well)."""
    wrong = []
    fsck = subprocess.run([tfstool, "fsck", image], capture_output=True)
    if fsck.returncode != 0:
        tail = fsck.stdout.decode(errors="replace").strip().splitlines()[-3:]
        wrong.append("fsck: " + " / ".join(tail))
    for name in names:
        got = subprocess.run([tfstool, "get", image, name], capture_output=True)
        if got.returncode != 0:
            wrong.append(f"{name}: acked, and not on the disk")
        elif got.stdout != killcheck_contents(name):
            wrong.append(f"{name}: acked, and not as written ({len(got.stdout)} bytes)")
    return wrong
