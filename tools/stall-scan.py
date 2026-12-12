#!/usr/bin/env python3
"""Finds, in the night runner's kept logs, every service init stopped as
hung when no test asked for it, and says whether the machine itself had
stood still just before (K?-blk-stall, blk-stall-2).

    tools/stall-scan.py [--since YYYYMMDD] [--service blk] [LOGS]

LOGS is the night runner's log directory (~/.cache/taaj-night/logs by
default: one directory per run, one per branch and try inside).

For each stop it prints:
- the program running then, and the longest "CPU 0 had no tick" gap of
  the 40 lines before it: a gap means the whole machine did not run (the
  host did not run it, or CPU 0 kept its interrupts off), not a stuck
  service;
- how many other kept logs, last written within 3 minutes of this one,
  also had a gap of a second or more: many means the host stood still
  for every machine at once; none means this machine alone.

A stop counts as asked for when, since the boot's last "Hello from
TheTaaJ", a line said "disk stall" (the shell's command) or "[blk] asked
to stall" - the tests that stall the disk on purpose (stall64-test). Note
"[fs] asked to stall" is the file service's own boot self-test, not the
disk's: counting it hid every real stop (the first version of this
script did).

The log's last-write time is its boot's end, so "within 3 minutes" is
coarse: a part's boot lasts one to three minutes.
"""
import argparse
import os
import re

GAP = re.compile(r"had no tick for ([0-9]+) ms")
# Logs that are copies or summaries of others: counted once, in the
# original.
SKIP = re.compile(r"test64-parts|\.text$|\.out$|\.plain$|/[a-z0-9-]*-[0-9]+(-retry|-ready)?\.log$")


def read(path):
    try:
        with open(path, errors="replace") as f:
            return f.read().splitlines()
    except OSError:
        return []


def stops(lines, service):
    """The line numbers of stops of `service` no test asked for, each with
    the program then running and the longest gap of the 40 lines before."""
    asked, program, found = False, "", []
    for i, line in enumerate(lines):
        if "Hello from TheTaaJ" in line:
            asked = False
        if "disk stall" in line or f"[{service}] asked to stall" in line:
            asked = True
        m = re.search(r'started (/\S+) for a program|ran "([^"]*)"|line: "([^"]*)"', line)
        if m:
            program = next(g for g in m.groups() if g)
        if f"{service} has not answered" in line and not asked:
            gaps = [int(g) for l in lines[max(0, i - 40):i] for g in GAP.findall(l)]
            found.append((i + 1, program, max(gaps, default=0)))
    return found


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("logs", nargs="?", default=os.path.expanduser("~/.cache/taaj-night/logs"))
    parser.add_argument("--since", default="", help="the first run to look at, YYYYMMDD")
    parser.add_argument("--service", default="blk")
    args = parser.parse_args()

    every = []  # (last write, path, longest gap) of every kept log
    for run in sorted(os.listdir(args.logs)):
        if run < args.since:
            continue
        for dirpath, _, names in os.walk(os.path.join(args.logs, run)):
            for name in names:
                path = os.path.join(dirpath, name)
                if SKIP.search(path):
                    continue
                lines = read(path)
                gaps = [int(g) for l in lines for g in GAP.findall(l)]
                every.append((os.path.getmtime(path), path, max(gaps, default=0), lines))

    total = 0
    for when, path, _, lines in every:
        found = stops(lines, args.service)
        if not found:
            continue
        total += 1
        near = [(p, g) for m, p, g, _ in every if p != path and abs(m - when) <= 180]
        silent = sorted((p, g) for p, g in near if g >= 1000)
        print(f"{os.path.relpath(path, args.logs)}")
        for number, program, gap in found[:1]:
            print(f"  line {number}: {args.service} stopped while {program!r} ran; longest gap just before: {gap} ms")
        print(f"  {len(found)} stop(s) in all; {len(silent)} of {len(near)} other logs within 3 min had a gap of 1 s or more")
        for p, g in silent:
            print(f"    {os.path.relpath(p, args.logs)}  {g} ms")
    print(f"{total} log(s) with a stop of {args.service} no test asked for")


if __name__ == "__main__":
    main()
