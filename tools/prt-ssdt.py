#!/usr/bin/env python3
"""tools/prt-ssdt.py OUT - an SSDT that gives QEMU's q35 PCI bridge in
slot 8 of bus 0 (prt-test.sh's pcie-pci-bridge, addr=0x8) a `_PRT` of
its own (K14's bridges), as many PCs' firmware gives their root ports:

    Scope (\\_SB.PCI0) {
        Device (PB08) {
            Name (_ADR, 0x00080000)
            Name (_PRT, Package () {    // slots 1-31 behind it, INTA#-INTD#
                Package () { 0x0001FFFF, 0, \\_SB.GSIF, 0 }, ...
            })
        }
    }

Each pin goes where q35's own wiring takes it - through the bridge's
swizzle, to the root's slot 8: GSI link GSIE + (slot + pin) mod 4 (GSIs
20-23, level, active high; aml's host test checks this against q35's
DSDT). So the devices behind the bridge work exactly as without the
table; what changes is who said where their pins go - the bridge's
_PRT, which power then names. Links, not GSI numbers: a number in a
_PRT means level and active low, and q35's lines are active high.

Written once into aml/testdata/prt-bridge-ssdt.aml (the bytes QEMU is
given, and aml's test loads); run again only to change it. No iasl on
the machines, so assembled here, as aml's tests assemble AML.
"""
import sys


def pkg_length(n):
    """AML's PkgLength for a body of n bytes (the length counts itself)."""
    for size in range(1, 5):
        total = n + size
        if size == 1 and total < 0x40:
            return bytes([total])
        if size > 1 and total < 1 << (4 + 8 * (size - 1)):
            out = [((size - 1) << 6) | (total & 0xF)]
            out += [(total >> (4 + 8 * k)) & 0xFF for k in range(size - 1)]
            return bytes(out)
    raise ValueError("too long")


def integer(v):
    if v == 0:
        return b"\x00"
    if v == 1:
        return b"\x01"
    if v < 0x100:
        return b"\x0a" + bytes([v])
    if v < 0x10000:
        return b"\x0b" + v.to_bytes(2, "little")
    return b"\x0c" + v.to_bytes(4, "little")


def root_path(a, b):
    """\\A.B: the root, DualNamePrefix, two segments."""
    return b"\\\x2e" + a + b


def package(items):
    body = bytes([len(items)]) + b"".join(items)
    return b"\x12" + pkg_length(len(body)) + body


def ssdt():
    entries = []
    for slot in range(1, 32):
        for pin in range(4):
            link = b"GSI" + bytes([ord("E") + (slot + pin) % 4])
            entries.append(package([integer(slot << 16 | 0xFFFF), integer(pin), root_path(b"_SB_", link), integer(0)]))
    prt = b"\x08_PRT" + package(entries)
    adr = b"\x08_ADR" + integer(0x00080000)
    device_body = b"PB08" + adr + prt
    device = b"\x5b\x82" + pkg_length(len(device_body)) + device_body
    scope_body = root_path(b"_SB_", b"PCI0") + device
    scope = b"\x10" + pkg_length(len(scope_body)) + scope_body
    table = bytearray(b"SSDT" + (36 + len(scope)).to_bytes(4, "little") + b"\x02\x00" + b"TAAJ  " + b"PRTBRIDG"
                      + (1).to_bytes(4, "little") + b"TAAJ" + (1).to_bytes(4, "little") + scope)
    table[9] = (-sum(table)) & 0xFF
    return bytes(table)


if __name__ == "__main__":
    if len(sys.argv) != 2:
        sys.exit("usage: prt-ssdt.py OUT")
    with open(sys.argv[1], "wb") as out:
        out.write(ssdt())
