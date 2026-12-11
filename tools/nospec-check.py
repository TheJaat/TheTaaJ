#!/usr/bin/env python3
"""K278: speculation gadgets (Spectre v1) in the kernel's system-call paths.

Two checks, both on the source alone (no build):

1. Every kernel call number (`abi::call`) is below the dispatcher's
   CALLS_LIMIT (`syscall.rs`), which the call number is masked to: a call
   at or above it would be answered UnknownCall.

2. Every place in the files a system call reaches where an integer
   converted to an index picks an entry of a table (`[x as usize]`,
   `.get(x as usize)`, and the handle table's slot lookup) is either
   masked (`nospec::` on the same line or the line before) or listed in
   tools/nospec-sites.txt with the reason it is not a gadget (the number
   is not a program's, or nothing is loaded through the entry). A new
   one fails the check until it is masked or listed: so new gadgets are
   caught where they are written.

Exit status 0 if both hold; 1, with what is wrong, if not.
"""
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
SRC = os.path.join(ROOT, "kernel", "kernel64", "src")
ABI = os.path.join(ROOT, "kernel", "abi", "src", "lib.rs")
SITES = os.path.join(ROOT, "tools", "nospec-sites.txt")

# The files a system call's arguments reach (syscall.rs's handlers and
# what they call with them). A new one goes here.
FILES = [
    "syscall.rs", "ipc.rs", "cap.rs", "process.rs", "debug.rs", "device.rs", "devices.rs",
    "mmio_devices.rs", "memory_object.rs", "futex.rs", "alarms.rs", "clock.rs", "signals.rs",
    "threads.rs", "interrupts.rs", "ioports.rs", "power.rs", "random.rs", "channel.rs",
    "tracing.rs", "account.rs", "exec.rs",
]

INDEX = re.compile(r"(\[|\.get\(|\.get_mut\()[^\]\)]*\bas usize\s*[\]\)]|\bslots\.get(_mut)?\(")


def calls_ok():
    text = open(os.path.join(SRC, "syscall.rs")).read()
    limit = re.search(r"pub const CALLS_LIMIT: u64 = (\d+);", text)
    if not limit:
        return ["syscall.rs: no CALLS_LIMIT"]
    limit = int(limit.group(1))
    abi = open(ABI).read()
    block = re.search(r"^pub mod call \{(.*?)^\}", abi, re.S | re.M)
    if not block:
        return ["abi: no `pub mod call`"]
    wrong = []
    for name, number in re.findall(r"pub const ([A-Z0-9_]+): u64 = (\d+);", block.group(1)):
        if int(number) >= limit:
            wrong.append(f"abi::call::{name} = {number} is not below CALLS_LIMIT ({limit}): raise it in syscall.rs")
    return wrong


def sites():
    found = []
    for name in FILES:
        path = os.path.join(SRC, name)
        if not os.path.exists(path):
            continue
        lines = open(path).read().split("\n")
        for n, line in enumerate(lines):
            if re.match(r"\s*#\[cfg\(test\)\]", line):
                break  # the tests come last in these files
            code = line.split("//")[0]
            if not INDEX.search(code):
                continue
            if "nospec::" in code or (n > 0 and "nospec::" in lines[n - 1]):
                continue
            found.append((name, " ".join(code.split())))
    return found


def listed():
    keys = set()
    if os.path.exists(SITES):
        for line in open(SITES):
            line = line.rstrip("\n")
            if not line or line.startswith("#"):
                continue
            file, code, _reason = line.split("\t", 2)
            keys.add((file, code))
    return keys


def main():
    problems = calls_ok()
    known = listed()
    unlisted = [site for site in sites() if site not in known]
    for file, code in unlisted:
        problems.append(f"{file}: an index not masked and not in tools/nospec-sites.txt: {code}")
    if "--list" in sys.argv:
        for file, code in sites():
            print(f"{file}\t{code}")
        return 0
    for problem in problems:
        print(f"nospec-check: {problem}")
    if problems:
        return 1
    print(f"nospec-check: every call below CALLS_LIMIT; {len(known)} reviewed index sites, no new one")
    return 0


if __name__ == "__main__":
    sys.exit(main())
