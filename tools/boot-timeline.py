#!/usr/bin/env python3
"""boot-timeline.py - where a boot's time goes (K23, K259).

Boots TheTaaJ in QEMU and stamps each line of the serial port with the
seconds since QEMU started, as it appears, until the shell says it is
ready (or a time limit). The kernel's log has no time of its own on each
line; stamped from outside, the gaps between lines show what is slow.

    usage: tools/boot-timeline.py IMAGE [--accel kvm|tcg] [--smp N]
                                        [--uefi] [--arch x86_64|aarch64]
                                        [--disk IMAGE] [--append LINE]
                                        [--runs N] [--until TEXT]
                                        [--limit SECONDS] [--quiet]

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
one slow boot does not decide. Lines come from a file QEMU writes, read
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
    line = ["qemu-system-x86_64", "-accel", args.accel, "-m", "512M",
            "-cdrom", args.image, "-boot", "d", "-smp", str(args.smp),
            "-display", "none", "-no-reboot", "-serial", "file:" + log]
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


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("image", help="the ISO (PC) or the flat kernel Image (AArch64)")
    parser.add_argument("--arch", choices=["x86_64", "aarch64"], default="x86_64")
    parser.add_argument("--accel", default="kvm", help="the PC's: kvm or tcg (AArch64 is always emulated)")
    parser.add_argument("--uefi", action="store_true", help="the PC through OVMF, not the BIOS")
    parser.add_argument("--smp", type=int, default=4)
    parser.add_argument("--disk", help="a TaajFS disk, attached as virtio as the tests do")
    parser.add_argument("--append", help="AArch64: the kernel's command line")
    parser.add_argument("--runs", type=int, default=1, help="boot N times; milestones as medians")
    parser.add_argument("--until", default="[shell] ready", help="the line that ends the boot")
    parser.add_argument("--limit", type=float, default=120.0)
    parser.add_argument("--quiet", action="store_true", help="only the milestones")
    args = parser.parse_args()
    if args.arch == "aarch64":
        args.accel = "tcg"

    runs = []
    for run in range(args.runs):
        stamped, done = boot(args)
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
    ended = all(done for _, done in runs)
    if not ended:
        print("(limit or end: '%s' not seen in every boot)" % args.until)
    return 0 if ended else 1


if __name__ == "__main__":
    sys.exit(main())
