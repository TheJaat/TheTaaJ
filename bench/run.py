#!/usr/bin/env python3
"""run.py - boots TheTaaJ or Linux on one QEMU machine and measures it
(bench-1, bench/README.md).

    usage: bench/run.py taaj|linux --iso ISO --disk DISK --out JSON
                        [--boots N] [--runs N] [--smp N] [--memory SIZE]
                        [--cpu MODEL] [--accel kvm|tcg] [--work DIR]

Both systems get the same machine (machine_args below): the same QEMU,
accelerator, CPU model, CPUs, memory, screen, CD drive, a raw disk as
virtio-blk-pci (cache=unsafe), a virtio-net-pci card on QEMU's user-mode
network, COM1 and a virtio console. Only the CD (the system) and the
disk's contents differ.

Two phases:
  boots   1 + N boots, the first not counted (it warms the host's cache
          of the image): QEMU's start to the shell's prompt on the serial
          line, read here as it comes (stamped within a few ms).
  bench   one boot, then `taajbench all` 1 + N times, the first not
          counted (it pays the VM's first touch of its memory): each
          measurement's N values.

A timed boot waits until no other QEMU runs on the host: other work's
VMs would be measured too. Run it under bench/run.sh, which holds the
host's perf lock.
"""

import argparse
import bisect
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import tempfile
import threading
import time

HERE = os.path.dirname(os.path.abspath(__file__))
HOST_PORT_FILE = "hostserver.port"


def machine_args(args, work):
    """The QEMU command line both systems boot with, but the CD and disk."""
    return [
        "qemu-system-x86_64", "-accel", args.accel, "-cpu", args.cpu,
        "-m", args.memory, "-smp", str(args.smp),
        "-display", "none", "-no-reboot",
        "-vga", "std", "-global", "VGA.xres=1024", "-global", "VGA.yres=768",
        "-cdrom", os.path.join(work, "system.iso"), "-boot", "d",
        "-drive", "file=%s,format=raw,if=none,cache=unsafe,id=disk0" % os.path.join(work, "disk.img"),
        "-device", "virtio-blk-pci,drive=disk0",
        "-netdev", "user,id=n0", "-device", "virtio-net-pci,netdev=n0",
        "-chardev", "socket,id=com1,path=%s,server=on,wait=off" % os.path.join(work, "com1"),
        "-serial", "chardev:com1",
        "-chardev", "file,id=vcon,path=%s" % os.path.join(work, "vcon"),
        "-device", "virtio-serial-pci,id=vserial",
        "-device", "virtconsole,chardev=vcon,bus=vserial.0,id=vconsole0",
        "-qmp", "unix:%s,server=on,wait=off" % os.path.join(work, "qmp"),
    ]


IGNORED = set()


def others_running(own):
    """How many QEMUs run that are not ours (nor --ignore-pid's)."""
    try:
        out = subprocess.run(["pgrep", "qemu-system"], capture_output=True, text=True).stdout.split()
    except OSError:
        return 0
    return len([pid for pid in out if int(pid) not in own and int(pid) not in IGNORED])


NO_WAIT = False


def wait_quiet_host(own):
    if NO_WAIT:
        return
    waited = 0
    while others_running(own):
        if waited % 300 == 0:
            print("run: another QEMU runs on the host - waiting before a timed step", flush=True)
        time.sleep(10)
        waited += 10


def quiet(own, step):
    """STEP's answer, from a run with no other QEMU on the host from its
    start to its end: one that another QEMU overlapped is done again."""
    while True:
        wait_quiet_host(own)
        answer = step()
        if NO_WAIT or not others_running(own):
            return answer
        print("run: another QEMU ran during the step: doing it again", flush=True)


class Machine:
    """One QEMU: its serial line and console read into self.text, each
    chunk stamped with seconds since QEMU started."""

    def __init__(self, args, work, log):
        self.work = work
        self.text = ""
        # (the text's length after a chunk, seconds since QEMU started
        # when it was read): when each byte came.
        self.stamps = []
        self.lock = threading.Lock()
        self.logfile = open(log, "w")
        for name in ("com1", "qmp", "vcon"):
            try:
                os.unlink(os.path.join(work, name))
            except FileNotFoundError:
                pass
        open(os.path.join(work, "vcon"), "w").close()
        self.command = machine_args(args, work)
        self.started = time.monotonic()
        self.qemu = subprocess.Popen(self.command, stdin=subprocess.DEVNULL, stdout=self.logfile,
                                     stderr=subprocess.STDOUT)
        self.serial = None
        for _ in range(500):
            try:
                s = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
                s.connect(os.path.join(work, "com1"))
                self.serial = s
                break
            except OSError:
                time.sleep(0.005)
        if self.serial is None:
            raise RuntimeError("cannot reach QEMU's serial line")
        self.done = False
        threading.Thread(target=self._read_serial, daemon=True).start()
        threading.Thread(target=self._read_console, daemon=True).start()
        self.qmp = None

    def now(self):
        return time.monotonic() - self.started

    def _add(self, data):
        text = data.decode("utf-8", "replace").replace("\r", "")
        stamp = self.now()
        with self.lock:
            self.text += text
            self.stamps.append((len(self.text), stamp))
            self.logfile.write(text)
            self.logfile.flush()

    def _read_serial(self):
        while not self.done:
            try:
                data = self.serial.recv(65536)
            except OSError:
                return
            if not data:
                return
            self._add(data)

    def _read_console(self):
        path = os.path.join(self.work, "vcon")
        with open(path, "rb") as f:
            while not self.done:
                data = f.read()
                if data:
                    self._add(data)
                else:
                    time.sleep(0.002)

    def wait_for(self, pattern, timeout, start=0):
        """Seconds since QEMU started when PATTERN came (its last byte read)
        after offset START of the text, and the offset after it; None on
        timeout."""
        regex = re.compile(pattern, re.M)
        limit = time.monotonic() + timeout
        while time.monotonic() < limit:
            with self.lock:
                found = regex.search(self.text, start)
                if found:
                    at = bisect.bisect_left(self.stamps, (found.end(), -1.0))
                    return self.stamps[at][1], found.end()
            if self.qemu.poll() is not None:
                return None
            time.sleep(0.002)
        return None

    def mark(self):
        with self.lock:
            return len(self.text)

    def send_serial(self, line):
        for ch in line:
            self.serial.sendall(ch.encode())
            time.sleep(0.002)

    def _qmp(self, command):
        if self.qmp is None:
            self.qmp = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
            self.qmp.connect(os.path.join(self.work, "qmp"))
            self.qmp_file = self.qmp.makefile("rw")
            self.qmp_file.readline()
            self._qmp({"execute": "qmp_capabilities"})
        self.qmp_file.write(json.dumps(command) + "\n")
        self.qmp_file.flush()
        while True:
            answer = json.loads(self.qmp_file.readline())
            if "return" in answer or "error" in answer:
                return answer

    def press(self, keys):
        names = keys.split("-")
        event = lambda name, down: {"type": "key", "data": {"down": down, "key": {"type": "qcode", "data": name}}}
        events = [event(n, True) for n in names] + [event(n, False) for n in reversed(names)]
        self._qmp({"execute": "input-send-event", "arguments": {"events": events}})

    def type_keys(self, text):
        for ch in text:
            self.press(KEYS[ch])
            time.sleep(0.05)
        self.press("ret")

    def stop(self):
        self.done = True
        if self.qemu.poll() is None:
            self.qemu.terminate()
            try:
                self.qemu.wait(10)
            except subprocess.TimeoutExpired:
                self.qemu.kill()
                self.qemu.wait()
        self.logfile.close()


KEYS = {" ": "spc", ".": "dot", "/": "slash", "-": "minus", "_": "shift-minus",
        ":": "shift-semicolon", "=": "equal"}
KEYS.update({c: c for c in "abcdefghijklmnopqrstuvwxyz0123456789"})


# --- each system's steps ---

class Taaj:
    """TheTaaJ: its own ISO and BIOS loader; the shell on the desktop's
    terminal, typed into with the keyboard; its log on COM1 and the
    virtio console."""

    name = "TheTaaJ"
    bench_dir = "."

    @staticmethod
    def boot(machine, timeout):
        marks = {}
        for key, pattern in (("kernel", r"Hello from TheTaaJ!"), ("desktop", r"\[display\] painted"),
                             ("shell", r"^\[shell\] ready")):
            found = machine.wait_for(pattern, timeout)
            if found is None:
                raise RuntimeError("TheTaaJ: no %r within %d s" % (pattern, timeout))
            marks[key] = found[0]
        found = machine.wait_for(r"\[kbd\] PS/2 keyboard ready", timeout)
        if found is None:
            raise RuntimeError("TheTaaJ: the keyboard never got ready")
        marks["prompt"] = marks["shell"]
        return marks

    @staticmethod
    def setup(machine):
        time.sleep(2)
        return None

    @staticmethod
    def run(machine, command, done, timeout):
        start = machine.mark()
        machine.type_keys(command)
        found = machine.wait_for(done, timeout, start)
        if found is None:
            raise RuntimeError("TheTaaJ: %r did not finish" % command)
        time.sleep(1)
        return machine.text[start:found[1]]


    # The desktop's own benchmark (K114, deskbench-test.sh's first step):
    # one composition of the screen, a window dragged a pixel at a time,
    # the pointer moved - the display's numbers from its log.
    DESKTOP = [
        ("compose", r"\[display\] one composition of the [0-9]+x[0-9]+ screen: median ([0-9]+) us", "us"),
        ("drag_fps", r"\[display\] dragging a window a pixel at a time: 200 frames in [0-9]+ ms, ([0-9]+) frames/s",
         "frames/s"),
        ("pointer_move", r"\[display\] the pointer moved 200 times: ([0-9]+) ns", "ns"),
    ]

    @staticmethod
    def desktop(machine, timeout):
        start = machine.mark()
        machine.type_keys("display bench")
        found = machine.wait_for(r"the pointer moved 200 times: [0-9]+ ns.*$", timeout, start)
        if found is None:
            raise RuntimeError("TheTaaJ: display bench did not finish")
        text = machine.text[start:found[1]]
        values = {}
        for name, pattern, _unit in Taaj.DESKTOP:
            got = re.search(pattern, text, re.M)
            if got:
                values[name] = float(got.group(1))
        time.sleep(2)
        return values


class Linux:
    """Alpine Linux's virt ISO: its own BIOS loader (syslinux, which reads
    COM1 too: the kernel's console is typed at its boot prompt), root's
    login on COM1, ext4 on the disk."""

    name = "Linux"
    bench_dir = "."

    @staticmethod
    def boot(machine, timeout):
        marks = {}
        found = machine.wait_for(r"boot:", timeout)
        if found is None:
            raise RuntimeError("Linux: no syslinux prompt")
        marks["loader"] = found[0]
        machine.send_serial("virt console=ttyS0,115200\r")
        found = machine.wait_for(r"login: ?$", timeout, found[1])
        if found is None:
            raise RuntimeError("Linux: no login prompt")
        marks["login"] = found[0]
        machine.send_serial("root\r")
        found = machine.wait_for(r":~# ", timeout, found[1])
        if found is None:
            raise RuntimeError("Linux: no shell prompt after the login")
        marks["prompt"] = found[0]
        marks["shell"] = found[0]
        return marks

    @staticmethod
    def setup(machine):
        for line in ("mount /dev/vda /mnt", "ip link set eth0 up", "ip addr add 10.0.2.15/24 dev eth0",
                     "ip route add default via 10.0.2.2", "export PATH=/mnt/bin:$PATH", "cd /mnt"):
            Linux.run(machine, line, None, 60)
        # What the guest is: its kernel, and its transparent huge pages
        # (mem_touch_big asks for them).
        text = Linux.run(machine, "echo GUEST $(uname -r) thp=$(cat /sys/kernel/mm/transparent_hugepage/enabled)",
                         None, 60)
        found = re.search(r"^GUEST (.*)$", text, re.M)
        return "kernel " + found.group(1) if found else None

    @staticmethod
    def run(machine, command, done, timeout):
        start = machine.mark()
        # The end mark typed as TB""END: the echo of the typed line never
        # matches what the shell prints.
        machine.send_serial(command + '; echo TB""END\r')
        found = machine.wait_for(r"^TBEND", timeout, start)
        if found is None:
            raise RuntimeError("Linux: %r did not finish" % command)
        return machine.text[start:found[1]]


RESULT = re.compile(r"^taajbench: ([a-z_0-9]+) ([0-9.]+) (\S+)$", re.M)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("system", choices=["taaj", "linux"])
    parser.add_argument("--iso", required=True)
    parser.add_argument("--disk", required=True)
    parser.add_argument("--out", required=True)
    parser.add_argument("--boots", type=int, default=5)
    parser.add_argument("--runs", type=int, default=5)
    parser.add_argument("--smp", type=int, default=2)
    parser.add_argument("--memory", default="2G")
    parser.add_argument("--cpu", default="host")
    parser.add_argument("--accel", default="kvm" if os.access("/dev/kvm", os.R_OK | os.W_OK) else "tcg")
    parser.add_argument("--work", default=None)
    parser.add_argument("--timeout", type=int, default=300)
    parser.add_argument("--boots-only", action="store_true", help="only the boots, no benchmark runs")
    parser.add_argument("--ignore-pid", type=int, action="append", default=[],
                        help="a QEMU not to wait for (one left running, idle, that will never end): "
                             "recorded in the results")
    parser.add_argument("--no-wait", action="store_true",
                        help="do not wait for other QEMUs to end (a trial run: the numbers are marked noisy)")
    args = parser.parse_args()
    global NO_WAIT
    NO_WAIT = args.no_wait
    IGNORED.update(args.ignore_pid)
    if args.accel == "tcg" and args.cpu == "host":
        args.cpu = "max"
    system = Taaj if args.system == "taaj" else Linux
    work = args.work or tempfile.mkdtemp(prefix="bench-", dir=os.path.dirname(os.path.abspath(args.out)))
    os.makedirs(work, exist_ok=True)
    os.symlink(os.path.abspath(args.iso), os.path.join(work, "system.iso")) if not os.path.exists(
        os.path.join(work, "system.iso")) else None
    disk = os.path.join(work, "disk.img")

    server = subprocess.Popen([sys.executable, "-I", os.path.join(HERE, "hostserver.py"),
                               os.path.join(work, HOST_PORT_FILE)])
    for _ in range(100):
        if os.path.exists(os.path.join(work, HOST_PORT_FILE)) and open(os.path.join(work, HOST_PORT_FILE)).read().strip():
            break
        time.sleep(0.05)
    port = int(open(os.path.join(work, HOST_PORT_FILE)).read())

    out = {"system": system.name, "command": None, "boots": [], "runs": [],
           "accel": args.accel, "cpu": args.cpu, "smp": args.smp, "memory": args.memory,
           "noisy": args.no_wait, "ignored_qemus": len(args.ignore_pid), "iso": os.path.basename(os.path.realpath(args.iso)),
           "qemu": subprocess.run(["qemu-system-x86_64", "--version"], capture_output=True,
                                  text=True).stdout.splitlines()[0]}
    try:
        # Boots: the first warms the host's cache of the image.
        for n in range(args.boots + 1):
            def one_boot():
                shutil.copyfile(args.disk, disk)
                machine = Machine(args, work, os.path.join(work, "boot-%d.log" % n))
                # The work directory as WORK: no host path in a result.
                out["command"] = " ".join(machine.command).replace(work, "WORK")
                try:
                    marks = system.boot(machine, args.timeout)
                    # Checked while this QEMU still runs, so its own pid is
                    # known: one that started during the boot is noise.
                    if not NO_WAIT and others_running({server.pid, machine.qemu.pid}):
                        marks = None
                finally:
                    machine.stop()
                return marks

            while True:
                wait_quiet_host({server.pid})
                marks = one_boot()
                if marks is not None:
                    break
                print("run: another QEMU ran during the boot: booting again", flush=True)
            print("run: %s boot %d: %s" % (system.name, n, ", ".join("%s %.2f s" % kv for kv in marks.items())),
                  flush=True)
            if n:
                out["boots"].append(marks)
        if args.boots_only:
            args.runs = -1
        # The benchmark: one boot, 1 + runs times.
        shutil.copyfile(args.disk, disk)
        wait_quiet_host({server.pid})
        machine = Machine(args, work, os.path.join(work, "bench.log")) if args.runs >= 0 else None
        try:
            if machine is None:
                raise StopIteration
            system.boot(machine, args.timeout)
            guest = system.setup(machine)
            if guest:
                out["guest"] = guest
            command = "taajbench all %s 10.0.2.2 %d" % (system.bench_dir, port)
            own = {server.pid, machine.qemu.pid}
            for n in range(args.runs + 1):
                text = quiet(own, lambda: system.run(machine, command, r"^taajbench: done all", args.timeout))
                values = {name: float(value) for name, value, unit in RESULT.findall(text)}
                units = {name: unit for name, value, unit in RESULT.findall(text)}
                failed = re.findall(r"^taajbench: FAILED .*$", text, re.M)
                print("run: %s run %d: %d values%s" % (system.name, n, len(values),
                                                       ", " + "; ".join(failed) if failed else ""), flush=True)
                out["units"] = units
                if failed:
                    out.setdefault("failures", []).extend(failed)
                if n:
                    out["runs"].append(values)
            if hasattr(system, "desktop"):
                for n in range(args.runs + 1):
                    values = quiet(own, lambda: system.desktop(machine, args.timeout))
                    print("run: %s desktop %d: %s" % (system.name, n, values), flush=True)
                    if n:
                        out["runs"][n - 1].update(values)
                for name, _pattern, unit in system.DESKTOP:
                    out["units"][name] = unit
        except StopIteration:
            pass
        finally:
            if machine is not None:
                machine.stop()
    finally:
        server.terminate()
        server.wait()
        if os.path.exists(disk):
            os.unlink(disk)
    with open(args.out, "w") as f:
        json.dump(out, f, indent=1)
    print("run: %s: written %s" % (system.name, args.out))


if __name__ == "__main__":
    main()
