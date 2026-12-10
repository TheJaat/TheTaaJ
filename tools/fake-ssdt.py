#!/usr/bin/env python3
"""fake-ssdt.py OUT [--tmp C] [--crt C] [--psv C] [--ac0 C] [--battery STATE,REMAINING,FULL,RATE] [--ac 0|1]

An SSDT for tests (K243 thermal-1, K17/K246 battery-1): QEMU has no
thermal zones, no battery and no AC adapter, so the tests give it some
with `-acpitable file=OUT`. The values are fixed per boot - the test
chooses them by making the table:

  \\_TZ.TZ00   a thermal zone: _TMP, _CRT, _PSV, _AC0 (degrees Celsius
              given, deci-Kelvin in the table, as ACPI says), _AL0 the
              fan \\_SB.FAN0, _TSP;
  \\_SB.FAN0   a fan (PNP0C0B) whose _PR0 is \\_SB.PFAN, a power resource
              with _STA/_ON/_OFF over a name (FONN) the test can see
              through the log;
  \\_SB.BAT0   a battery (PNP0C0A): _STA, _BIF, _BST (mWh, mW);
  \\_SB.ADP0   an AC adapter (ACPI0003): _PSR.

Hand-assembled AML (no iasl on these machines): the encodings are
ACPI 6.5's section 20.2. Also used to make the host tests' tables
(devices/testdata).
"""
import struct
import sys

ROOT = b"\\"


def pkg_length(body_len):
    # PkgLength counts its own bytes (ACPI 20.2.4).
    for n in (1, 2, 3, 4):
        total = body_len + n
        if n == 1 and total < 0x40:
            return bytes([total])
        if n > 1 and total < (1 << (4 + 8 * (n - 1))):
            out = [((n - 1) << 6) | (total & 0xF)]
            rest = total >> 4
            for _ in range(n - 1):
                out.append(rest & 0xFF)
                rest >>= 8
            return bytes(out)
    raise ValueError("too long")


def seg(name):
    name = name.encode()
    assert 1 <= len(name) <= 4
    return name.ljust(4, b"_")


def namestring(path):
    """'\\_SB.FAN0', '_TMP' or 'TZ00'."""
    root = path.startswith("\\")
    parts = [p for p in path.lstrip("\\").split(".") if p]
    out = ROOT if root else b""
    if len(parts) == 1:
        return out + seg(parts[0])
    if len(parts) == 2:
        return out + b"\x2E" + seg(parts[0]) + seg(parts[1])
    return out + b"\x2F" + bytes([len(parts)]) + b"".join(seg(p) for p in parts)


def integer(v):
    if v == 0:
        return b"\x00"
    if v == 1:
        return b"\x01"
    if v < 0x100:
        return b"\x0A" + bytes([v])
    if v < 0x10000:
        return b"\x0B" + struct.pack("<H", v)
    if v < 0x100000000:
        return b"\x0C" + struct.pack("<I", v)
    return b"\x0E" + struct.pack("<Q", v)


def string(s):
    return b"\x0D" + s.encode() + b"\x00"


def package(items):
    body = bytes([len(items)]) + b"".join(items)
    return b"\x12" + pkg_length(len(body)) + body


def name(n, value):
    return b"\x08" + namestring(n) + value


def method(n, args, body):
    inner = namestring(n) + bytes([args]) + body
    return b"\x14" + pkg_length(len(inner)) + inner


def ret(value):
    return b"\xA4" + value


def store(value, target):
    return b"\x70" + value + namestring(target)


def scope(n, body):
    inner = namestring(n) + body
    return b"\x10" + pkg_length(len(inner)) + inner


def device(n, body):
    inner = namestring(n) + body
    return b"\x5B\x82" + pkg_length(len(inner)) + inner


def thermal_zone(n, body):
    inner = namestring(n) + body
    return b"\x5B\x85" + pkg_length(len(inner)) + inner


def power_resource(n, level, order, body):
    inner = namestring(n) + bytes([level]) + struct.pack("<H", order) + body
    return b"\x5B\x84" + pkg_length(len(inner)) + inner


def eisa_id(text):
    """'PNP0C0A' as ACPI's compressed id (a DWord, bytes as stored)."""
    c = lambda ch: ord(ch) - 0x40
    v = (c(text[0]) << 26) | (c(text[1]) << 21) | (c(text[2]) << 16) | int(text[3:], 16)
    return integer(struct.unpack("<I", struct.pack(">I", v))[0])


def dk(celsius):
    # Tenths of a kelvin.
    return integer(int(round(celsius * 10 + 2732)))


def table(body, oem_table=b"TAAJFAKE"):
    length = 36 + len(body)
    header = b"SSDT" + struct.pack("<I", length) + bytes([2, 0]) + b"TAAJ  " + oem_table + struct.pack("<I", 1) + b"TAAJ" + struct.pack("<I", 1)
    data = bytearray(header + body)
    data[9] = (-sum(data)) & 0xFF
    return bytes(data)


def build(tmp=None, crt=None, psv=None, ac0=None, battery=None, ac=None):
    sb = b""
    tz = b""
    if tmp is not None:
        sb += power_resource("PFAN", 0, 0,
                             name("FONN", integer(0))
                             + method("_STA", 0, ret(namestring("FONN")))
                             + method("_ON", 0, store(integer(1), "FONN"))
                             + method("_OFF", 0, store(integer(0), "FONN")))
        sb += device("FAN0", name("_HID", eisa_id("PNP0C0B")) + name("_PR0", package([namestring("\\_SB.PFAN")])))
        zone = name("_TMP", dk(tmp)) + name("_TSP", integer(100))
        if crt is not None:
            zone += name("_CRT", dk(crt))
        if psv is not None:
            zone += name("_PSV", dk(psv))
        if ac0 is not None:
            zone += name("_AC0", dk(ac0)) + name("_AL0", package([namestring("\\_SB.FAN0")]))
        tz = scope("\\_TZ", thermal_zone("TZ00", zone))
    if battery is not None:
        state, remaining, full, rate = battery
        bif = package([integer(0), integer(50000), integer(full), integer(1), integer(11100), integer(full // 10), integer(full // 20),
                       integer(1), integer(1), string("FAKE1"), string("0001"), string("LION"), string("TheTaaJ")])
        bst = package([integer(state), integer(rate), integer(remaining), integer(11100)])
        sb += device("BAT0", name("_HID", eisa_id("PNP0C0A")) + name("_UID", integer(1)) + name("_STA", integer(0x1F)) + name("_BIF", bif) + name("_BST", bst))
    if ac is not None:
        sb += device("ADP0", name("_HID", string("ACPI0003")) + name("_PSR", integer(ac)))
    body = (scope("\\_SB", sb) if sb else b"") + tz
    return table(body)


def main(argv):
    out = argv[1]
    args = argv[2:]
    kw = {}
    i = 0
    while i < len(args):
        k, v = args[i], args[i + 1]
        i += 2
        if k == "--battery":
            kw["battery"] = tuple(int(x) for x in v.split(","))
        elif k == "--ac":
            kw["ac"] = int(v)
        else:
            kw[k[2:]] = float(v)
    with open(out, "wb") as f:
        f.write(build(**kw))


if __name__ == "__main__":
    main(sys.argv)
