#!/usr/bin/env python3
"""profile-report.py PROFILE [TOP] - where a sampled host program's time
went (J115): the samples a program wrote (fileserver/examples/
committime.rs with PROFILE=...: "EXE path", "BASE hex", "END hex", then
a sample a line, "S rip ret ret ..."), each address in the program named
by addr2line (one outside it is "[a library]": libc's memcpy, say), and
the functions with the most samples printed twice:

  self       the function the CPU was in
  inclusive  the function was on the stack (once a sample, however
             deep it recurs) - what it and all it called cost

TOP (default 25) of each, as a share of all samples. Build the program
with frame pointers (RUSTFLAGS="-C force-frame-pointers=yes"), or the
inclusive list stops at the first frame without one.
"""

import collections
import subprocess
import sys


def main():
    path = sys.argv[1]
    top = int(sys.argv[2]) if len(sys.argv) > 2 else 25
    exe, base, end, samples = None, 0, 0, []
    with open(path) as f:
        for line in f:
            word, _, rest = line.rstrip("\n").partition(" ")
            if word == "EXE":
                exe = rest
            elif word == "BASE":
                base = int(rest, 16)
            elif word == "END":
                end = int(rest, 16)
            elif word == "S":
                samples.append([int(a, 16) for a in rest.split()])
    if not exe or not samples:
        sys.exit("profile-report: no samples in " + path)
    # A return address is after its call: the call is the byte before.
    def place(address, returned):
        return address - base - (1 if returned else 0) if base <= address < end else None
    wanted = set()
    for stack in samples:
        wanted.add(place(stack[0], False))
        wanted.update(place(a, True) for a in stack[1:])
    wanted.discard(None)
    ordered = sorted(wanted)
    query = "".join(f"0x{a:x}\n" for a in ordered)
    named = subprocess.run(["addr2line", "-f", "-C", "-e", exe], input=query, capture_output=True, text=True, check=True).stdout.split("\n")
    # A function's line, then its file:line, for each address.
    names = {None: "[a library]"}
    for at, address in enumerate(ordered):
        name = named[2 * at] if 2 * at < len(named) else "??"
        names[address] = short(name)
    own = collections.Counter()
    within = collections.Counter()
    for stack in samples:
        own[names[place(stack[0], False)]] += 1
        seen = {names[place(stack[0], False)]}
        seen.update(names[place(a, True)] for a in stack[1:])
        for name in seen:
            within[name] += 1
    total = len(samples)
    print(f"{total} samples")
    for title, counter in (("self", own), ("inclusive", within)):
        print(f"\n{title}:")
        for name, count in counter.most_common(top):
            print(f"  {100 * count / total:5.1f}%  {name}")


def short(name):
    """A Rust name, cut to a line."""
    return name[:140]


if __name__ == "__main__":
    main()
