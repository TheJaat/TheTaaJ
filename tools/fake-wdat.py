#!/usr/bin/env python3
"""fake-wdat.py OUT [--broken] - an ACPI WDAT for tests (K223, watchdog-wdat-1).

QEMU has no table for its watchdogs, so the tests give it one with
`-acpitable file=OUT`: q35's, the ICH9's TCO timer, where SeaBIOS puts it
(ACPI ports at 0x600, so the TCO at 0x660; the chipset's registers at
0xFED1C000). The actions are those firmware gives on such a PC, each with
the register, shift and mask the ICH9's datasheet has for it. One count is
1.2 s: the TCO steps in 0.6 s, and resets the machine the second time it
runs out.

  --broken   the register that lets it reset the machine is at 4 MiB, in
             the machine's memory: a table the kernel must refuse.
"""
import struct
import sys

RESET, SET_COUNTDOWN, GET_RUNNING, SET_RUNNING, SET_STOPPED = 1, 6, 8, 9, 11
GET_REBOOT, SET_REBOOT, GET_STATUS, SET_STATUS = 16, 17, 32, 33
READ, WRITE, COUNT, KEEP = 0, 2, 3, 0x80
MEMORY, PORT = 0, 1

TCO = 0x660
RLD, STS1, STS2, CNT1, TMR = TCO, TCO + 4, TCO + 6, TCO + 8, TCO + 0x12
GCS = 0xFED1C000 + 0x3410


def entry(action, does, space, size, shift, address, value, mask):
    """One instruction. `size`: 2 for 16 bits, 3 for 32."""
    return struct.pack("<BBHBBBBQII", action, does, 0, space, 8 << (size - 1), shift, size, address, value, mask)


def table(gcs):
    entries = [
        entry(RESET, WRITE, PORT, 2, 3, STS1, 1, 1),  # a first timeout forgotten
        entry(RESET, WRITE, PORT, 2, 0, RLD, 1, 0xFFFF),
        entry(SET_COUNTDOWN, COUNT | KEEP, PORT, 2, 0, TMR, 0, 0x3FF),
        entry(GET_RUNNING, READ, PORT, 2, 11, CNT1, 0, 1),
        entry(SET_RUNNING, WRITE | KEEP, PORT, 2, 11, CNT1, 0, 1),
        entry(SET_STOPPED, WRITE | KEEP, PORT, 2, 11, CNT1, 1, 1),
        entry(GET_REBOOT, READ, MEMORY, 3, 5, gcs, 0, 1),
        entry(SET_REBOOT, WRITE | KEEP, MEMORY, 3, 5, gcs, 0, 1),
        entry(GET_STATUS, READ, PORT, 2, 1, STS2, 1, 1),
        entry(SET_STATUS, WRITE, PORT, 2, 1, STS2, 3, 3),
    ]
    body = struct.pack("<IHBBB3xIIIB3xI", 32, 0xFFFF, 0xFF, 0xFF, 0xFF, 1200, 0x3FF, 2, 1, len(entries)) + b"".join(entries)
    header = struct.pack("<4sIBB6s8sI4sI", b"WDAT", 36 + len(body), 1, 0, b"TAAJ  ", b"TAAJWDAT", 1, b"TAAJ", 1)
    whole = bytearray(header + body)
    whole[9] = -sum(whole) & 0xFF
    return bytes(whole)


def main():
    arguments = sys.argv[1:]
    broken = "--broken" in arguments
    names = [a for a in arguments if a != "--broken"]
    if len(names) != 1:
        sys.exit(__doc__)
    with open(names[0], "wb") as f:
        f.write(table(0x400000 if broken else GCS))


main()
