#!/usr/bin/env python3
"""boot-timeline.py - where a boot's time goes (K23, K259).

Boots TheTaaJ in QEMU and stamps each line of the serial port with the
seconds since QEMU started, as it appears, until the shell says it is
ready (or a time limit). The kernel's log has no time of its own on each
line; stamped from outside, the gaps between lines show what is slow.

    usage: tools/boot-timeline.py IMAGE [--accel kvm|tcg] [--smp N]
                                        [--uefi] [--arch x86_64|aarch64]
                                        [--boot-from cdrom|virtio|nvme|ide]
                                        [--disk IMAGE] [--append LINE]
                                        [--runs N] [--until TEXT]
                                        [--limit SECONDS] [--quiet]
                                        [--chart] [--svg FILE] [--save FILE]
           tools/boot-timeline.py --log FILE [--chart] [--svg FILE] [--quiet]
           tools/boot-timeline.py --self-test

IMAGE is the ISO on a PC (BIOS, or UEFI with --uefi), and the flat
kernel Image on AArch64 (QEMU's -kernel, as aarch64-boot.sh boots it;
--append is then its command line, the device tree's bootargs).

Prints (unless --quiet) every line with its time, the ten biggest gaps -
the line after each gap is what was waited for - each self-test with the
time it took, and when each program first spoke. Then the boot's
milestones (K259):

  loader      the loader's first line (stage 2's, or TheTaaJBoot's)
  kernel      the kernel's first line ("Hello from TheTaaJ!")
  self-tests  the last self-test line before the kernel says it is done
  boot done   "[kernel] boot done": init and the services start now
  desktop     the window server's first frame ("[display] painted")
  services    init's "started: ..." line: every service it starts at boot
  shell       "[shell] ready"

With --runs N it boots N times and prints each milestone's median, so
one slow boot does not decide.

The boot as a chart (K259 step 1, as `systemd-analyze plot` draws one),
from the first boot:
  --chart       as text: a row each, its start and length - the firmware
                and loader (to the kernel's first line), the kernel (to
                "boot done"), each service init launched, then the
                desktop, the services and the shell as moments
  --svg FILE    the same chart as an SVG picture
  --save FILE   the stamped lines, as printed, to chart again later
  --log FILE    no boot: the lines saved by --save
  --self-test   the parts that need no QEMU, on a made-up boot

Each service's row comes from init's "[init] start times, ms since
boot:" line: when it began launching each one, by the system's own
clock, and when it was done ("end"). That clock starts with the kernel,
so it is placed on QEMU's time at the kernel's first line; a launch's
length is the gap to the next one's start. A launch is init's part -
the process made, and the service's first answer where init waits for
one - not all of the service's own start. Lines come from a file QEMU writes, read
every 5 ms, so a stamp can be late by that much.
"""

import argparse
import os
import re
import statistics
import subprocess
import sys
import tempfile
import time

OVMF = "/usr/share/ovmf/OVMF.fd"

BOOT_DONE = re.compile(r"^\[kernel\] boot done")
# (name, the pattern of its line; each looked for after the one before).
MILESTONES = [
    ("loader", re.compile(r"^\[stage2\] started|TheTaaJBoot")),
    ("kernel", re.compile(r"Hello from TheTaaJ!")),
    ("self-tests", None),  # the last [selftest] line before "boot done"
    ("boot done", BOOT_DONE),
    ("desktop", re.compile(r"^\[display\] painted")),
    ("services", re.compile(r"^\[init\] started: ")),
    ("shell", re.compile(r"^\[shell\] ready")),
]
TAG = re.compile(r"^\[([a-z][a-z0-9_-]*)\]")


def command(args, log):
    """The QEMU command line for one boot."""
    if args.arch == "aarch64":
        line = ["qemu-system-aarch64", "-M", "virt", "-cpu", "cortex-a72", "-m", "512M",
                "-smp", str(args.smp), "-display", "none", "-no-reboot", "-nic", "none",
                "-serial", "file:" + log, "-kernel", args.image]
        if args.append:
            line += ["-append", args.append]
        if args.disk:
            line += ["-drive", "file=%s,if=none,id=d0,format=raw,snapshot=on" % args.disk,
                     "-device", "virtio-blk-device,drive=d0"]
        return line
    line = ["qemu-system-x86_64", "-accel", args.accel, "-m", "512M", "-smp", str(args.smp),
            "-display", "none", "-no-reboot", "-serial", "file:" + log]
    # Where the image is booted from (K259): QEMU's CD drive by default,
    # as the tests boot; or the same hybrid image as a disk (its MBR for
    # BIOS, its ESP partition for UEFI), as an installed system boots -
    # the CD's emulation reads the kernel far slower than a disk's.
    if args.boot_from == "cdrom":
        line += ["-cdrom", args.image, "-boot", "d"]
    else:
        snapshot = "file=%s,if=none,id=boot0,format=raw,snapshot=on" % args.image
        device = {"virtio": "virtio-blk-pci,drive=boot0,bootindex=0",
                  "nvme": "nvme,drive=boot0,serial=boot0,bootindex=0",
                  "ide": "ide-hd,drive=boot0,bootindex=0"}[args.boot_from]
        line += ["-drive", snapshot, "-device", device]
    if args.uefi:
        line += ["-bios", OVMF]
    if args.disk:
        line += ["-drive", "file=%s,if=virtio,format=raw,snapshot=on" % args.disk]
    return line


def boot(args):
    """One boot: [(seconds since QEMU started, line)], and whether it ended."""
    with tempfile.TemporaryDirectory() as work:
        log = os.path.join(work, "serial")
        open(log, "w").close()
        start = time.monotonic()
        qemu = subprocess.Popen(command(args, log), stdout=subprocess.DEVNULL,
                                stderr=subprocess.DEVNULL)
        stamped, partial, done = [], b"", False
        try:
            with open(log, "rb") as serial:
                while time.monotonic() - start < args.limit and not done:
                    chunk = serial.read()
                    if not chunk:
                        if qemu.poll() is not None:
                            break
                        time.sleep(0.005)
                        continue
                    now = time.monotonic() - start
                    partial += chunk
                    *lines, partial = partial.split(b"\n")
                    for line in lines:
                        text = line.decode("utf-8", "replace").rstrip("\r")
                        stamped.append((now, text))
                        if args.until in text:
                            done = True
        finally:
            qemu.kill()
            qemu.wait()
    return stamped, done


def boot_done(stamped):
    return next((i for i, (_, t) in enumerate(stamped) if BOOT_DONE.search(t)), None)


def milestones(stamped):
    """{name: seconds} for the milestones this boot reached."""
    found, after, done = {}, 0, boot_done(stamped)
    for name, pattern in MILESTONES:
        if pattern is None:
            tests = [i for i, (_, t) in enumerate(stamped[:done]) if t.startswith("[selftest]")]
            if tests:
                found[name] = stamped[tests[-1]][0]
            continue
        for i in range(after, len(stamped)):
            if pattern.search(stamped[i][1]):
                found[name] = stamped[i][0]
                after = i
                break
    return found


def services(stamped):
    """[(seconds, name)]: when each program first spoke after the kernel was done."""
    start = boot_done(stamped)
    if start is None:
        return []
    seen, order = set(), []
    for at, text in stamped[start + 1:]:
        tag = TAG.match(text)
        if tag and tag.group(1) not in seen and tag.group(1) not in ("kernel", "selftest"):
            seen.add(tag.group(1))
            order.append((at, tag.group(1)))
    return order


def self_tests(stamped):
    """[(seconds, line)]: each self-test line and the time since the line before it."""
    return [(at - (stamped[i - 1][0] if i else 0.0), text)
            for i, (at, text) in enumerate(stamped) if text.startswith("[selftest]")]


INIT_TIMES = re.compile(r"\[init\] start times, ms since boot:(.*)")
# The moments a program stamps with the system's own clock (boot-fast-1):
# the serial line's stamps come late by what waits ahead in it - on a
# boot of 10 KB of services' lines, a tenth of a second.
OWN_CLOCK = [
    ("desktop", re.compile(r"^\[display\] painted .*; (\d+\.\d+) ms after the kernel started")),
    ("shell", re.compile(r"^\[shell\] ready .*; (\d+\.\d+) ms after the kernel started")),
]
STAMPED = re.compile(r"^\s*(\d+\.\d+)  (.*)$")


def read_saved(lines):
    """Lines saved by --save (as printed: "  1.234  text")."""
    stamped = []
    for line in lines:
        found = STAMPED.match(line.rstrip("\n"))
        if found:
            stamped.append((float(found.group(1)), found.group(2)))
    return stamped


def init_times(stamped):
    """init's launches: [(name, start ms, end ms)] by the system's clock,
    from its "start times" line; empty if it has none."""
    for _, line in stamped:
        found = INIT_TIMES.search(line)
        if not found:
            continue
        marks = []
        for word in found.group(1).split():
            name, _, ms = word.rpartition("@")
            try:
                marks.append((name, float(ms)))
            except ValueError:
                pass  # a line cut short
        return [(name, at, marks[i + 1][1]) for i, (name, at) in enumerate(marks[:-1]) if name != "end"]
    return []


def own_clock(stamped):
    """{name: ms after the kernel's start}, by the system's own clock: init's
    start and its launches' end (its start times line), the desktop's
    first frame and the shell's prompt (their own lines)."""
    found = {}
    for _, line in stamped:
        times = INIT_TIMES.search(line)
        if times and "init" not in found:
            for word in times.group(1).split():
                name, _, ms = word.rpartition("@")
                try:
                    at = float(ms)
                except ValueError:
                    continue
                if name == "init":
                    found["init"] = at
                elif name == "end":
                    found["launched"] = at
                elif "first launch" not in found:
                    found["first launch"] = at
        for name, pattern in OWN_CLOCK:
            hit = pattern.search(line)
            if hit and name not in found:
                found[name] = float(hit.group(1))
    return found


OWN_ORDER = ["init", "first launch", "launched", "desktop", "shell"]


def chart_rows(stamped):
    """The chart: [(label, start s, length s)] on QEMU's time; a length
    of 0 is a moment."""
    found = milestones(stamped)
    rows = []
    kernel = found.get("kernel")
    if kernel is not None:
        rows.append(("firmware and loader", 0.0, kernel))
        done = found.get("boot done")
        if done is not None:
            rows.append(("kernel", kernel, done - kernel))
        for name, start, end in init_times(stamped):
            label = "init's own start" if name == "init" else "init starts " + name
            rows.append((label, kernel + start / 1000, (end - start) / 1000))
        own = own_clock(stamped)
        for name in ("desktop", "shell"):
            if name in own:
                rows.append((name + ", its own clock", kernel + own[name] / 1000, 0.0))
    for name in ("desktop", "services", "shell"):
        if name in found:
            rows.append((name, found[name], 0.0))
    return rows


def text_chart(rows, width=60):
    """The rows as lines of text, each with a bar on a common scale."""
    end = max((start + length for _, start, length in rows), default=0.0) or 1.0
    lines = []
    for label, start, length in rows:
        bar = "|" if length == 0 else "#" * max(1, int(length / end * width))
        lines.append("%-28.28s %7.3f %7.3f  %s%s" % (label, start, length, " " * int(start / end * width), bar))
    return lines


def svg_chart(rows):
    """The rows as an SVG picture: a bar each, a red mark for a moment."""
    end = max((start + length for _, start, length in rows), default=0.0) or 1.0
    scale, left, row, top = 800 / end, 220, 22, 30
    height = top + row * len(rows) + 20
    out = ['<svg xmlns="http://www.w3.org/2000/svg" width="%d" height="%d" font-family="sans-serif" font-size="12">' % (left + 840, height),
           '<rect width="100%" height="100%" fill="white"/>']
    second = 0
    while second <= end:
        x = left + second * scale
        out.append('<line x1="%.1f" y1="%d" x2="%.1f" y2="%d" stroke="#ddd"/>' % (x, top - 10, x, height - 10))
        out.append('<text x="%.1f" y="%d">%d s</text>' % (x + 2, top - 14, second))
        second += 1
    for i, (label, start, length) in enumerate(rows):
        y = top + i * row
        out.append('<text x="4" y="%d">%s</text>' % (y + 14, label.replace("&", "&amp;").replace("<", "&lt;")))
        x, wide = left + start * scale, max(1.0, length * scale)
        if length == 0:
            out.append('<line x1="%.1f" y1="%d" x2="%.1f" y2="%d" stroke="#c00" stroke-width="2"/>' % (x, y + 2, x, y + row - 4))
        else:
            out.append('<rect x="%.1f" y="%d" width="%.1f" height="%d" fill="#4a7ab5"/>' % (x, y + 3, wide, row - 8))
        out.append('<text x="%.1f" y="%d" fill="#555">%.3f s</text>' % (x + wide + 4, y + 14, start + length))
    out.append("</svg>")
    return "\n".join(out) + "\n"


SAMPLE = """\
  0.412  [stage2] started
  0.950  Hello from TheTaaJ!
  1.100  [selftest] timer: 10 interrupts in 100 ms (expected 100)
  1.650  [kernel] boot done
  1.700  [init] reading init.conf
  1.900  [init] started: registry fs logd shell; supervising
  1.901  [init] start times, ms since boot: registry@760.0 fs@790.5 logd@830.0 shell@850.0 end@950.0
  2.300  [shell] ready - type a command (try help)
"""

OWN_SAMPLE = [
    (1.9, "[init] start times, ms since boot: init@700.5 registry@760.0 fs@790.5 end@950.0"),
    (2.0, "[display] painted the 1280x800 screen from ring 3 (framebuffer at 0x1000); 980.2 ms after the kernel started"),
    (2.3, "[shell] ready - type a command (try help); 1001.0 ms after the kernel started"),
]


def self_test():
    """The parts that need no QEMU, on a made-up boot."""
    stamped = read_saved(SAMPLE.splitlines())
    assert len(stamped) == 8, stamped
    assert init_times(stamped) == [("registry", 760.0, 790.5), ("fs", 790.5, 830.0), ("logd", 830.0, 850.0), ("shell", 850.0, 950.0)]
    rows = chart_rows(stamped)
    assert [r[0] for r in rows] == ["firmware and loader", "kernel", "init starts registry", "init starts fs",
                                    "init starts logd", "init starts shell", "services", "shell"], rows
    assert rows[0] == ("firmware and loader", 0.0, 0.95)
    assert rows[1][1] == 0.95 and abs(rows[1][2] - 0.7) < 1e-9, rows[1]
    # init's clock starts with the kernel: placed at the kernel's first line.
    assert abs(rows[3][1] - (0.95 + 0.7905)) < 1e-9 and abs(rows[3][2] - 0.0395) < 1e-9, rows[3]
    assert rows[-1] == ("shell", 2.3, 0.0)
    # A line cut short (init's buffer is finite) loses only its last mark.
    assert init_times([(1.0, "[init] start times, ms since boot: a@1.0 b@2.5 c@3")]) == [("a", 1.0, 2.5), ("b", 2.5, 3.0)]
    assert init_times([(1.0, "[init] start times, ms since boot: a@1.0 b@2.")]) == [("a", 1.0, 2.0)]
    assert init_times([(1.0, "no such line")]) == []
    # A boot that never reached the kernel: no rows.
    assert chart_rows([(5.0, "nothing")]) == []
    lines = text_chart(rows)
    assert len(lines) == len(rows) and "#" in lines[0] and lines[-1].rstrip().endswith("|")
    picture = svg_chart(rows)
    assert picture.startswith("<svg") and picture.count("<rect") == 1 + 6, picture
    # The system's own clock: init's start, its launches, the desktop, the shell.
    assert own_clock(OWN_SAMPLE) == {"init": 700.5, "first launch": 760.0, "launched": 950.0, "desktop": 980.2, "shell": 1001.0}, own_clock(OWN_SAMPLE)
    assert own_clock(stamped) == {"first launch": 760.0, "launched": 950.0}, own_clock(stamped)
    assert init_times(OWN_SAMPLE)[0] == ("init", 700.5, 760.0)
    print("boot-timeline: self-test passed")
    return 0


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("image", nargs="?", help="the ISO (PC) or the flat kernel Image (AArch64)")
    parser.add_argument("--arch", choices=["x86_64", "aarch64"], default="x86_64")
    parser.add_argument("--accel", default="kvm", help="the PC's: kvm or tcg (AArch64 is always emulated)")
    parser.add_argument("--uefi", action="store_true", help="the PC through OVMF, not the BIOS")
    parser.add_argument("--boot-from", choices=["cdrom", "virtio", "nvme", "ide"], default="cdrom",
                        help="the image on QEMU's CD drive (the default, as the tests boot), or as a disk (K259)")
    parser.add_argument("--smp", type=int, default=4)
    parser.add_argument("--disk", help="a TaajFS disk, attached as virtio as the tests do")
    parser.add_argument("--append", help="AArch64: the kernel's command line")
    parser.add_argument("--runs", type=int, default=1, help="boot N times; milestones as medians")
    parser.add_argument("--until", default="[shell] ready", help="the line that ends the boot")
    parser.add_argument("--limit", type=float, default=120.0)
    parser.add_argument("--quiet", action="store_true", help="only the milestones")
    parser.add_argument("--chart", action="store_true", help="the first boot as a chart")
    parser.add_argument("--svg", help="the chart as an SVG picture")
    parser.add_argument("--save", help="the first boot's stamped lines, to chart again (--log)")
    parser.add_argument("--log", help="no boot: lines saved by --save")
    parser.add_argument("--self-test", action="store_true")
    args = parser.parse_args()
    if args.self_test:
        return self_test()
    if not args.image and not args.log:
        parser.error("an IMAGE, --log FILE or --self-test")
    if args.arch == "aarch64":
        args.accel = "tcg"
    if args.log:
        args.runs = 1

    runs = []
    for run in range(args.runs):
        if args.log:
            with open(args.log) as saved:
                stamped = read_saved(saved)
            done = any(args.until in text for _, text in stamped)
        else:
            stamped, done = boot(args)
        if not run and args.save:
            with open(args.save, "w") as out:
                out.writelines("%7.3f  %s\n" % (at, text) for at, text in stamped)
        if not stamped:
            print("boot-timeline: nothing on the serial port", file=sys.stderr)
            return 1
        runs.append((stamped, done))
        if args.quiet or run:
            continue
        for at, text in stamped:
            print("%7.3f  %s" % (at, text))
        gaps = sorted(((stamped[i][0] - (stamped[i - 1][0] if i else 0.0), i)
                       for i in range(len(stamped))), reverse=True)[:10]
        print("\nthe biggest gaps (the line after each is what was waited for):")
        for gap, i in gaps:
            before = stamped[i - 1][1] if i else "(QEMU started)"
            print("  %6.3f s  before %-60.60s  after %.60s" % (gap, stamped[i][1], before))
        print("\nthe self-tests (each line's time since the line before it):")
        for took, text in self_tests(stamped):
            print("  %6.3f s  %.90s" % (took, text))
        print("\nwhen each program first spoke, after the kernel was done:")
        for at, name in services(stamped):
            print("  %7.3f  %s" % (at, name))

    if args.chart or args.svg:
        rows = chart_rows(runs[0][0])
        if args.chart:
            print("\nthe boot as a chart (start and length in s; init's launches by its own clock):")
            for line in text_chart(rows):
                print("  " + line)
        if args.svg:
            with open(args.svg, "w") as out:
                out.write(svg_chart(rows))

    firmware = "UEFI" if args.uefi else ("BIOS" if args.arch == "x86_64" else "-kernel")
    print("\nmilestones (%s %s %s, %d CPUs; %s):" % (
        args.arch, firmware, args.accel, args.smp,
        "median of %d boots" % args.runs if args.runs > 1 else "one boot"))
    each = [milestones(stamped) for stamped, _ in runs]
    for name, _ in MILESTONES:
        times = [m[name] for m in each if name in m]
        if times:
            print("  %-10s %7.3f s%s" % (name, statistics.median(times),
                                       "  (%s)" % ", ".join("%.2f" % t for t in times)
                                       if len(times) > 1 else ""))
    # The same by the system's own clock (boot-fast-1): ms after the
    # kernel's start, with no serial line in between.
    own = [own_clock(stamped) for stamped, _ in runs]
    if any(own):
        print("by the system's own clock (ms after the kernel's start):")
        for name in OWN_ORDER:
            times = [o[name] for o in own if name in o]
            if times:
                print("  %-12s %7.1f ms%s" % (name, statistics.median(times),
                                            "  (%s)" % ", ".join("%.1f" % t for t in times)
                                            if len(times) > 1 else ""))
    ended = all(done for _, done in runs)
    if not ended:
        print("(limit or end: '%s' not seen in every boot)" % args.until)
    return 0 if ended else 1


if __name__ == "__main__":
    sys.exit(main())
