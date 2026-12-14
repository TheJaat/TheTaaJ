#!/usr/bin/env python3
"""linux-faults.py - the faults of faults.py done to Linux, on this PC (K215).

  linux-faults.py KERNEL BUSYBOX LOG [--runs N] [--seed N] [--lock PATH]
                  [--kinds a,b,...]

KERNEL is an x86-64 Linux bzImage whose PIIX disk driver, ext4 and serial
console are built in (WSL's own kernel is one: C:\\Program Files\\WSL\\
tools\\kernel); BUSYBOX a static busybox. Nothing is downloaded: the
guest is that kernel, an initramfs made here (busybox and an /init
script), and an ext4 disk made here with mkfs.ext4 - 512 MiB of memory,
two CPUs and KVM, as TheTaaJ's runs have.

The guest's /init mounts the disk and starts a writer, as faults.py runs
killcheck: thirty files of 8 KiB, each written, fsync'd with its
directory, and only then said ("linux: acked NAME") - what TaajFS does
before the file service answers. /init keeps the writer running as init
keeps a service: if it dies it is started again, and goes on from the
first file not yet acked. The faults that both systems can be given:

The fault comes after a random number of files were acked, and a random
jitter less than one file's write: a random point of the writes, on both
systems, however fast each writes. Linux here writes a file in about
2.5 ms (fsync is cheap: the disk is QEMU's, cache=unsafe), too fast for
the host to time a fault from the log, so the guest times its own: the
writer marks the moment, and /init, spinning on the mark, gives the
fault. A fault that came after the writer was done is counted "missed",
not "recovered".

  service   the writer killed (SIGKILL) - TheTaaJ's is a service killed
            by `kill`
  power     the power cut: the guest reset at once by sysrq `b` (no sync,
            no unmount), and QEMU, run with -no-reboot, ends; what QEMU
            was given is in the image, as when TheTaaJ's QEMU is killed.
            Then e2fsck and every acked file checked on the host, and the
            disk booted again (the journal replayed at the mount)
  memory    memory starved: a program growing until the OOM killer ends
            it (TheTaaJ's: `memuser grab`)
  gone      the disk gone with the machine on: its SCSI device deleted,
            as when its cable comes off (TheTaaJ's: every request to the
            disk fails). Then the power, and the disk, as for `power`

(TheTaaJ's disk driver crash and display crash have no Linux equal: its
drivers are in the kernel, and the guest has no desktop.)

Recovered, as in faults.py: the guest answers again (its /init says
"linux: alive" after the fault, within 60 s), every acked file is on the
disk as written, and the file system is consistent (e2fsck -fn after a
clean stop; after a power cut, -fy replays the journal and must find
nothing else to fix). LOG.report has the table and the times.
"""
import argparse
import fcntl
import os
import random
import re
import subprocess
import sys
import time

SIZE = 8192
COUNT = 30

INIT = r"""#!/bin/busybox sh
/bin/busybox --install -s /bin
mount -t proc proc /proc
mount -t sysfs sys /sys
mount -t devtmpfs dev /dev
for word in $(cat /proc/cmdline); do
    case $word in
        fault=*) FAULT=${word#fault=} ;;
        after=*) AFTER=${word#after=} ;;
        jitter=*) JITTER=${word#jitter=} ;;
        set=*) SET=${word#set=} ;;
    esac
done
up() { cut -d' ' -f1 /proc/uptime; }
mount -t ext4 /dev/sda /mnt || { echo "linux: the disk would not mount"; poweroff -f; }
echo "linux: ready at $(up)"
[ -n "$SET" ] || { echo "linux: alive"; sleep 2; sync; poweroff -f; }

# The writer: each file written, fsync'd, its directory fsync'd, and only
# then said - from the first one not said yet.
writer() {
    i=0
    while [ $i -lt 30 ]; do
        # The fault's moment: AFTER files acked.
        [ $i -eq "$AFTER" ] && : > /fault-now
        name=$SET$i
        if ! grep -q "^$name\$" /acked 2>/dev/null; then
            yes "linux file $name" | head -c 8192 > /mnt/$name || return 1
            sync /mnt/$name && sync /mnt || return 1
            echo "$name" >> /acked
            # Through printk, which writes to the serial port before it
            # returns: a tty's buffer is lost at the reset.
            echo "linux: acked $name" > /dev/kmsg
        fi
        i=$((i + 1))
    done
}
: > /acked
supervise() {
    while true; do
        writer &
        pid=$!
        echo $pid > /writer.pid
        wait $pid && break
        echo "linux: the writer ended - restarting it at $(up)"
    done
    : > /writer-done
    echo "linux: the writer is done at $(up)"
}
supervise &
super=$!
echo 1 > /proc/sys/kernel/sysrq
# The fault: spinning (a builtin test, microseconds) until the writer
# marks its moment, then JITTER microseconds more.
while [ ! -e /fault-now ] && [ ! -e /writer-done ]; do :; done
usleep "$JITTER"
[ -e /writer-done ] && echo "linux: the fault missed: the writer was done"
case $FAULT in
    service)
        kill -9 "$(cat /writer.pid)" && echo "linux: killed the writer at $(up)" ;;
    memory)
        echo "linux: starving memory at $(up)"
        awk 'BEGIN { s = "xxxxxxxxxxxxxxxx"; while (1) s = s s }'
        echo "linux: the memory eater ended ($?) at $(up)" ;;
    gone)
        echo 1 > /sys/block/sda/device/delete
        kill $super
        echo "linux: the disk is gone" > /dev/kmsg
        # Without its disk: the writer's files must fail, and not be said.
        echo none > /mnt/after-it 2>/dev/null && sync /mnt/after-it 2>/dev/null && echo "linux: a file written with no disk" > /dev/kmsg
        echo "linux: cut the power now" > /dev/kmsg
        echo b > /proc/sysrq-trigger ;;
    power)
        echo "linux: cut the power now" > /dev/kmsg
        echo b > /proc/sysrq-trigger ;;
esac
echo "linux: alive at $(up)"
wait $super
umount /mnt && echo "linux: unmounted"
poweroff -f
"""


def cpio_newc(entries):
    """An initramfs: (name, mode, data) entries, as `cpio -H newc` writes."""
    out = bytearray()
    for ino, (name, mode, data) in enumerate(entries + [("TRAILER!!!", 0, b"")], start=1):
        encoded = name.encode() + b"\0"
        header = "070701" + "".join(f"{v:08x}" for v in (
            ino if name != "TRAILER!!!" else 0, mode, 0, 0, 1, 0, len(data), 0, 0, 0, 0, len(encoded), 0))
        out += header.encode() + encoded
        out += b"\0" * (-len(out) % 4)
        out += data
        out += b"\0" * (-len(out) % 4)
    return bytes(out)


def contents(name):
    line = f"linux file {name}\n".encode()
    return (line * (SIZE // len(line) + 1))[:SIZE]


def make_initramfs(busybox, path):
    with open(busybox, "rb") as f:
        box = f.read()
    entries = [("bin", 0o040755, b""), ("proc", 0o040755, b""), ("sys", 0o040755, b""), ("dev", 0o040755, b""),
               ("mnt", 0o040755, b""), ("bin/busybox", 0o100755, box), ("init", 0o100755, INIT.encode())]
    with open(path, "wb") as f:
        f.write(cpio_newc(entries))


class Guest:
    def __init__(self, kernel, initrd, disk, log, append, lock):
        self.args = ["qemu-system-x86_64", "-accel", "kvm" if os.access("/dev/kvm", os.W_OK) else "tcg",
                     "-m", "512M", "-smp", "2", "-display", "none", "-no-reboot",
                     "-kernel", kernel, "-initrd", initrd, "-append", f"console=ttyS0 panic=-1 printk.devkmsg=on {append}",
                     "-drive", f"file={disk},format=raw,if=ide,cache=unsafe", "-serial", f"file:{log}"]
        self.log, self.lock_path, self.lock = log, lock, None

    def start(self):
        if self.lock_path:
            self.lock = open(self.lock_path, "a")
            fcntl.flock(self.lock, fcntl.LOCK_EX)
        open(self.log, "wb").close()
        self.qemu = subprocess.Popen(self.args, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
        self.began = time.monotonic()

    def text(self):
        with open(self.log, "rb") as f:
            return f.read()

    def wait_for(self, what, seconds):
        deadline = time.monotonic() + seconds
        while time.monotonic() < deadline:
            if what in self.text():
                return time.monotonic() - self.began
            if self.qemu.poll() is not None:
                return None
            time.sleep(0.05)
        return None

    def end(self, kill=False, seconds=120):
        if kill:
            self.qemu.kill()
        try:
            self.qemu.wait(timeout=seconds)
        except subprocess.TimeoutExpired:
            self.qemu.kill()
            self.qemu.wait()
        if self.lock:
            fcntl.flock(self.lock, fcntl.LOCK_UN)
            self.lock.close()
            self.lock = None


def check_disk(disk, names, replay):
    """What is wrong with the disk: e2fsck's findings, and acked files
    missing or not as written."""
    wrong = []
    if replay:
        # The journal replayed, as a mount would; anything more fixed is
        # damage.
        fixed = subprocess.run(["e2fsck", "-fy", disk], capture_output=True)
        if fixed.returncode >= 4 or (fixed.returncode & 1 and b"recovering journal" not in fixed.stdout + fixed.stderr):
            wrong.append(f"e2fsck -fy: exit {fixed.returncode}")
    checked = subprocess.run(["e2fsck", "-fn", disk], capture_output=True)
    if checked.returncode != 0:
        wrong.append(f"e2fsck -fn: exit {checked.returncode}")
    for name in names:
        got = subprocess.run(["debugfs", "-R", f"cat /{name}", disk], capture_output=True)
        if got.stdout != contents(name):
            wrong.append(f"{name}: acked, and {len(got.stdout)} bytes not as written")
    return wrong


def one_run(a, run, initrd):
    seed = a.seed + run
    rng = random.Random(seed)
    kind = rng.choice(a.kinds)
    after = rng.randrange(0, COUNT - 1)
    jitter = rng.randrange(0, 2500)
    disk = f"{a.log}.{run}.disk"
    if os.path.exists(disk):
        os.remove(disk)
    subprocess.run(["mkfs.ext4", "-q", "-F", disk, "48M"], check=True, capture_output=True)
    kset = "f" + "abcdefghij"[run % 10]
    result = {"run": run, "seed": seed, "kind": kind, "what": f"{kind} after {after} acked", "problems": [], "answered": None}
    log = f"{a.log}.{run}"
    g = Guest(a.kernel, initrd, disk, log, f"fault={kind} after={after} jitter={jitter} set={kset}", a.lock)
    g.start()
    try:
        if g.wait_for(b"linux: ready", 120) is None:
            result["problems"].append("never ready")
            return result
        if kind in ("power", "gone"):
            # The guest resets itself; QEMU (-no-reboot) then ends.
            g.end(seconds=120)
            text = g.text()
            if b"linux: cut the power now" not in text:
                result["problems"].append("the moment never came")
            if b"the fault missed" in text:
                result["missed"] = True
            if kind == "gone" and (b"linux: the disk is gone" not in text or b"a file written with no disk" in text):
                result["problems"].append("the disk did not go")
            names = [n.decode() for n in re.findall(rb"linux: acked (\S+)", text)]
            result["acked"] = len(names)
            result["problems"] += check_disk(disk, names, replay=True)
            # Booted again: the time to a usable disk.
            again = Guest(a.kernel, initrd, disk, log + ".again", "", a.lock)
            again.start()
            took = again.wait_for(b"linux: alive", 120)
            again.end()
            result["answered"] = took
            if took is None:
                result["problems"].append("did not come up again")
            return result
        fault_at = g.wait_for(b"linux: alive", 120)
        if fault_at is None:
            result["problems"].append("no answer after the fault")
        if g.wait_for(b"linux: the writer is done", 120) is None:
            result["problems"].append("the writer never finished")
        g.end(seconds=60)
        text = g.text()
        if b"the fault missed" in text:
            result["missed"] = True
        marks = re.findall(rb"linux: (?:killed the writer|starving memory) at ([0-9.]+)", text)
        back = re.findall(rb"linux: (?:the writer ended - restarting it|the memory eater ended \(\d+\)) at ([0-9.]+)", text)
        if marks and back:
            result["answered"] = float(back[0]) - float(marks[0])
        names = [n.decode() for n in re.findall(rb"linux: acked (\S+)", text)]
        result["acked"] = len(names)
        if len(names) != COUNT:
            result["problems"].append(f"{len(names)} of {COUNT} files acked")
        result["problems"] += check_disk(disk, names, replay=False)
    finally:
        if g.qemu.poll() is None:
            g.end(kill=True)
        elif g.lock:
            g.end()
    return result


def verdict(r):
    if r["problems"]:
        return "NOT RECOVERED: " + "; ".join(r["problems"])
    return "missed" if r.get("missed") else "recovered"


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("kernel")
    parser.add_argument("busybox")
    parser.add_argument("log")
    parser.add_argument("--runs", type=int, default=20)
    parser.add_argument("--seed", type=int, default=1)
    parser.add_argument("--lock")
    parser.add_argument("--kinds", default="service,power,memory,gone")
    a = parser.parse_args()
    a.kinds = a.kinds.split(",")
    initrd = a.log + ".initrd"
    make_initramfs(a.busybox, initrd)
    try:
        return go(a, initrd)
    finally:
        os.remove(initrd)


def go(a, initrd):
    results = []
    for run in range(a.runs):
        r = one_run(a, run, initrd)
        results.append(r)
        # Space: a run's disk and logs are kept only when it failed.
        if not r["problems"]:
            for leftover in (f"{a.log}.{run}.disk", f"{a.log}.{run}", f"{a.log}.{run}.again"):
                if os.path.exists(leftover):
                    os.remove(leftover)
        state = verdict(r)
        print(f"linux-faults: run {run} (seed {r['seed']}): {r['what']}: {state}", flush=True)
    lines = ["run  seed  fault                     acked  answered s  verdict"]
    for r in results:
        answered = f"{r['answered']:.2f}" if r["answered"] is not None else "-"
        lines.append(f"{r['run']:3}  {r['seed']:4}  {r['what'][:24]:24}  {r.get('acked', '-'):>5}  {answered:>10}  {verdict(r)}")
    failed = [r for r in results if r["problems"]]
    missed = [r for r in results if r.get("missed") and not r["problems"]]
    lines.append(f"linux-faults: {len(results) - len(failed) - len(missed)} of {len(results)} runs recovered"
                 f", {len(missed)} missed (the fault came after the writes), {len(failed)} not recovered")
    with open(a.log + ".report", "w") as f:
        f.write("\n".join(lines) + "\n")
    print("\n".join(lines))
    return 1 if failed else 0


if __name__ == "__main__":
    sys.exit(main())
