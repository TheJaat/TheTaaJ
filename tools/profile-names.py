#!/usr/bin/env python3
"""profile-names.py: names the program addresses of a `profile -r` run
(fs-pages-1) by their functions, and adds up each function's time.

TheTaaJ's programs go on the disk without their symbols, so `profile`
names only the kernel's places; a program's are addresses. Build the
program again exactly as it is built, with the linker's map of where
each function went (a build with `strip = false` is not the same code:
lld lays it out differently), and boot with the kernel's `aslr=off`, so
each program is where it was linked:

    cd user && CARGO_TARGET_X86_64_UNKNOWN_NONE_HARDFLOAT_RUSTFLAGS="-C link-arg=-Map=/some/where/fs.map" \
        RUSTC_BOOTSTRAP=1 cargo build --release --bin fs --target-dir /some/where
        (from make, for its PATH and environment; check the binary is the same)
    profile -s 20 -p fs -r          (in TheTaaJ, its output kept in LOG)
    tools/profile-names.py LOG --map fs=/some/where/fs.map

usage: profile-names.py LOG [--map NAME=MAP ...] [-n LINES] [--samples]

Each line: the share of all the time the samples stand for, the time,
the program (or `kernel`) and the function; with --samples, the share
of the samples and their number.
"""

import argparse
import bisect
import collections
import re
import sys

# A program's place, then a kernel function's: its name last, as it may
# hold spaces ("<A as B>::f").
RAW_USER = re.compile(r"^raw (\d+) u (0x[0-9a-f]+) (\d+) (\d+)\s*$")
RAW_KERNEL = re.compile(r"^raw - k (.+) (\d+) (\d+)\s*$")
RAW_NAME = re.compile(r"^raw name (\d+) (\S+)\s*$")
END = re.compile(r"^raw end (\d+) (\d+)\s*$")
# The process list `profile` prints names pids by ("    12.3%  45 ms  57 fs").
BY_PROGRAM = re.compile(r"^ +[0-9.]+% +[0-9]+ ms +(\d+) (\S+)\s*$")


# A symbol's line in lld's map: its address, its load address, its size,
# its alignment, then its name - not an input section (`file:(.text.x)`)
# nor an output one (`.text`).
MAP_LINE = re.compile(r"^\s+([0-9a-f]+)\s+[0-9a-f]+\s+[0-9a-f]+\s+\d+\s+(\S.*)$")


def read_map(path):
    """The map's functions: their addresses, sorted, and their names."""
    found = {}
    with open(path, encoding="utf-8", errors="replace") as f:
        for line in f:
            got = MAP_LINE.match(line)
            if not got:
                continue
            name = got.group(2).strip()
            if name.startswith(".") or ":(" in name or name.startswith("<internal>") or name.startswith("PROVIDE"):
                continue
            found.setdefault(int(got.group(1), 16), name)
    addresses = sorted(found)
    return addresses, [found[a] for a in addresses]


def name_of(table, address):
    """The function `address` is in: the last one that starts at or below it."""
    addresses, names = table
    i = bisect.bisect_right(addresses, address) - 1
    return names[i] if i >= 0 else "%#x" % address


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n\n")[0])
    parser.add_argument("log")
    parser.add_argument("--map", action="append", default=[], help="NAME=MAP, the program's linker map")
    parser.add_argument("-n", type=int, default=40, help="how many lines (40)")
    parser.add_argument("--samples", action="store_true",
                        help="rank by samples counted plainly, not by the time each stands for: best for busy code "
                             "(a CPU idle with its ticks stopped is sampled once, as it wakes, for the whole span)")
    args = parser.parse_args()
    maps = {}
    for item in args.map:
        name, _, path = item.partition("=")
        if not path:
            sys.exit("profile-names.py: --map is NAME=MAP")
        maps[name] = read_map(path)

    with open(args.log, "rb") as f:
        text = f.read().decode("utf-8", "replace").replace("\r", "")
    pids = {}
    user = collections.defaultdict(lambda: [0, 0])
    kernel = collections.defaultdict(lambda: [0, 0])
    total = None
    for line in text.split("\n"):
        got = BY_PROGRAM.match(line)
        if got:
            pids[got.group(1)] = got.group(2)
        got = RAW_NAME.match(line)
        if got:
            pids[got.group(1)] = got.group(2)
        got = RAW_USER.match(line)
        into = None
        if got:
            pid, where, ns, samples = got.groups()
            into = user[(pid, where)]
        else:
            got = RAW_KERNEL.match(line)
            if got:
                where, ns, samples = got.groups()
                into = kernel[where]
        if into is not None:
            into[0] += int(ns)
            into[1] += int(samples)
        got = END.match(line)
        if got:
            total = (int(got.group(1)), int(got.group(2)))
    if total is None:
        sys.exit("profile-names.py: no `raw end` line in %s: was profile run with -r?" % args.log)

    by_function = collections.defaultdict(lambda: [0, 0])
    by_program = collections.defaultdict(list)
    for (pid, address), counts in user.items():
        by_program[pids.get(pid, "pid " + pid)].append((address, counts))
    for program, places in by_program.items():
        table = maps.get(program)
        for address, (ns, samples) in places:
            into = by_function[(program, name_of(table, int(address, 16)) if table else address)]
            into[0] += ns
            into[1] += samples
    for function, (ns, samples) in kernel.items():
        into = by_function[("kernel", function)]
        into[0] += ns
        into[1] += samples

    which = 1 if args.samples else 0
    whole = total[which]
    shown = sum(counts[which] for counts in by_function.values())
    if args.samples:
        print("of %d samples, %d in these places (%.1f%%)" % (whole, shown, 100.0 * shown / max(whole, 1)))
    else:
        print("of %d ms the samples stand for, %d ms in these places (%.1f%%)" % (whole // 1_000_000, shown // 1_000_000, 100.0 * shown / max(whole, 1)))
    for (program, function), counts in sorted(by_function.items(), key=lambda item: -item[1][which])[: args.n]:
        if args.samples:
            print("%6.1f%% %6d  %s  %s" % (100.0 * counts[1] / max(whole, 1), counts[1], program, function))
        else:
            print("%6.1f%% %8.1f ms  %s  %s" % (100.0 * counts[0] / max(whole, 1), counts[0] / 1e6, program, function))


if __name__ == "__main__":
    main()
