#!/usr/bin/env python3
"""fake-ssdt.py OUT [--tmp C] [--crt C] [--hot C] [--psv C] [--ac0 C] [--battery STATE,REMAINING,FULL,RATE] [--drain MWH,FLOOR] [--ac 0|1] [--ec 1] [--lid-closes-after N] [--cst 1] [--pss 1] [--tss 1] [--pts 1] [--touchpad 1] [--pins 1] [--backlight 1] [--platform BASE] [--tz-notify N,C] [--cpc 1] [--psd 1] [--fan-levels 1]

An SSDT for tests (K243 thermal-1, K17/K246 battery-1): QEMU has no
thermal zones, no battery and no AC adapter, so the tests give it some
with `-acpitable file=OUT`. The values are fixed per boot - the test
chooses them by making the table:

  \\_TZ.TZ00   a thermal zone: _TMP, _CRT, _HOT (with --hot), _PSV, _AC0 (degrees Celsius
              given, deci-Kelvin in the table, as ACPI says), _AL0 the
              fan \\_SB.FAN0, _TSP;
  \\_TZ.TZ00   with --tz-notify N,C (m7-power-1, K17): a zone that
              notifies - _TMP a method returning TMPV (--tmp at the
              start), _TZP 600 (read every 60 s), _TSP 20, _TC1 4 and
              _TC2 3 (the passive formula); and a lid \\_SB.LID0, open,
              whose _LID stands for the firmware's event source (an EC
              query, say): at its Nth reading it stores C degrees in
              TMPV and does Notify (\\_TZ.TZ00, 0x80), as firmware does
              when a zone's temperature moves - so the zone is read
              warmer well before its 60 s;
  \\_SB.FAN0   a fan (PNP0C0B) whose _PR0 is \\_SB.PFAN, a power resource
              with _STA/_ON/_OFF over a name (FONN) the test can see
              through the log;
  \\_SB.FAN1   with --fan-levels 1 (k243-sensors-1): ACPI 4.0's fan with
              levels, listed by the zone's _AC0 (60 °C) and _AC1 (45 °C)
              in place of --ac0's FAN0: _FIF (revision 0, no fine grain,
              step 1, low speed notification), _FPS with four states -
              0 RPM, 1200 RPM named by _AC1's trip point, 2400 RPM named
              by none, 4800 RPM named by _AC0 - so _AC1 alone gives 1200
              RPM where the proportional guess would give 2400; _FSL
              storing its level in LVL_ and doing Notify (FAN1, 0x80);
              _FST saying 1150 RPM at level 1 (a little slow) and 4750
              at level 3; _PS0/_PS3 keeping its D-state in PSTA;
  \\_SB.BAT0   a battery (PNP0C0A): _STA, _BIF, _BST (mWh, mW);
  \\_SB.BAT0   with --drain MWH,FLOOR (battery-trip-1, K17): a battery
              that notifies - _BST a method whose remaining capacity
              falls by MWH at each read, down to FLOOR, and _BTP a
              method keeping its trip in BTPV; when the remaining
              capacity falls under a trip set, _BST does Notify
              (\\_SB.BAT0, 0x80) and clears the trip, as firmware does
              when the charge passes the level it was asked to tell;
  \\_SB.ADP0   an AC adapter (ACPI0003): _PSR;
  \\_SB.EC0    with --ec (ec-1): an embedded controller (PNP0C09), _CRS
              ports 0x62/0x66, _GPE 0x17, an EmbeddedControl region
              ECOR with fields TMPC (byte 0: degrees Celsius) and BRMC
              (bytes 2-3: the battery's remaining mWh), _REG (stores its
              second argument in ECOK), _Q50 (stores 1 in QHIT). With
              --ec, the zone's _TMP is a method reading TMPC (--tmp is
              then not needed), and the battery's _BST its remaining
              capacity from BRMC;
  \\_SB.LID0   with --lid-closes-after N (lid-1): a lid (PNP0C0D) whose
              _LID is 1 (open) for its first N readings and 0 (closed)
              after - a lid closed while the machine runs, as QEMU has
              no lid to close.
  \\_SB.CPX0   with --pss 1 (pss-1, K157) too: _PCT (both registers
              Intel's fixed hardware: the MSRs), _PSS with 2400, 1800 and
              800 MHz (35, 20 and 6 W, 10 us), and _PPC a method returning
              1 (the top state not allowed).
  \\_SB.CPX0   with --tss 1 (tstates-apply-1, K157) too: _PTC (both
              registers Intel's fixed hardware), _TSS with 100, 75, 50
              and 25 % of the clock (IA32_CLOCK_MODULATION 0, 0x1C,
              0x18, 0x14: bit 4 and the duty cycle in eighths; 4000,
              3000, 2000 and 1000 mW, 5 us), and _TPC a method returning
              1 (at most 75 %).
  \\_SB.CPX0   with --cpc 1 (m7-power-1, K157) too: _CPC revision 3 -
              performance 40 highest, 30 nominal, 12 lowest nonlinear,
              8 lowest; desired, minimum and maximum the CPU's MSRs
              (IA32_HWP_REQUEST 0x774, as Intel's tables say them),
              the counters APERF/MPERF, autonomous selection 1, and
              800 and 3000 MHz the lowest and nominal frequencies.
  \\_SB.CPX0   with --psd 1 (m7-power-1, K157) and --pss 1: _PSD -
              domain 0, SW_ALL, 2 processors (only CPX0 names it: a
              count that disagrees, as firmware gets wrong).
  \\_SB.PCI0.I2C1  with --touchpad 1 (i2c-hid-1, K220): an I2C
              controller on PCI (_ADR 0x00150001: 00:15.1, as Intel's
              first Serial IO I2C is), its counts in FMCN and SSCN, and
              under it TPD0, a HID-over-I2C touchpad (ELAN0001, _CID
              PNP0C50): _CRS an I2cSerialBusV2 at 0x15, 400 kHz, and a
              GpioInt on pin 0x55 of \\_SB.GPO0; _DSM answering the
              HID-over-I2C GUID's function 1 with its HID descriptor's
              register, 0x20. And TPD1, a second one switched off (_STA
              0) - QEMU has no I2C controller a PC would, nor a touchpad.
  \\_SB.I2CA  with --pins 1 (k220-k245-1, K220): the controllers only
              ACPI describes. I2CA, AMD's I2C controller (AMDI0010):
              Memory32Fixed 0xFEDC2000, 4 KiB, Interrupt (Level,
              ActiveHigh) { 10 }; under it TPD2, a touchpad (PNP0C50) at
              0x2C, 1 MHz asked, its GpioInt (Edge, ActiveBoth) pin 0x9 of
              \\_SB.GPO1. GPO1, AMD's GPIO controller (AMDI0030): 0xFED81500,
              1 KiB, Interrupt { 7 }. GPO0, Intel's Sunrise Point-LP GPIO
              controller (INT344B), the one --touchpad's TPD0 names: three
              communities, 0xFDAF0000, 0xFDAE0000, 0xFDAC0000 (64 KiB
              each), Interrupt { 14 }. GPO2, a GPIO controller switched off
              (_STA 0). Nothing is at those addresses: power only reads the
              namespace.
  \\_SB.GPF0  with --platform BASE (platform-dev-1, K220): controllers
              only ACPI describes, at BASE - in the window the kernel gives
              a PC's such devices in (AMD's FCH I2C controllers' pages,
              0xFEDC2000-0xFEDC6FFF), where nothing else is and no
              E820 range covers - for the kernel to grant
              (abi::device::PLATFORM): GPF0, AMD's
              GPIO controller (AMDI0030), QWordMemory BASE+0x500, 1 KiB,
              Interrupt (Edge, ActiveHigh) { 5 }; I2CF, AMD's I2C
              controller (AMDI0010), QWordMemory BASE+0x2000, 4 KiB,
              Interrupt (Edge, ActiveHigh) { 3 }, with TPF0 on it, a
              touchpad (PNP0C50) at 0x2C whose GpioInt (Edge, ActiveBoth)
              is pin 0x9 of GPF0. And four the kernel must refuse: GPF1 in
              GPF0's page (BASE+0x800: granted already), GPR0 in RAM
              (0x100500), GPK0 on the IO APIC's page (0xFEC00500) - and
              GPH0 in the PCI hole (0x90000500), no device's place.
  \\_PTS      with --pts 1 (K13): "prepare to sleep", one argument,
              stored in \\PTSA (0xFF until it runs) - QEMU's DSDT has
              none, so the power test gives it one to see power run it
              with 5 before switching off.
  \\_SB.CPX0   with --cst 1 (cst-1, K157): a processor (ACPI0007, _UID 0)
              whose _CST has three idle states - C1 a halt (Intel's
              fixed hardware, class 1), C2 mwait hint 0x10, hardware
              coordinated (class 2), C3 a read of port 0x415 (System
              I/O) - latencies 1, 50 and 100 us, powers 1000, 500 and
              100 mW. QEMU's own processors have no _CST.

  \\_SB.GFX0.LCD0 with --backlight 1 (brightness-1, K220): a panel whose
              brightness the firmware sets - _BCL (100 on mains, 40 on
              battery; levels 10, 20, 40, 70, 100), _BCM storing its
              argument in BLVL (70 at the start), _BQC returning BLVL.
              QEMU's display has no ACPI backlight.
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


def region(n, space, offset, length):
    return b"\x5B\x80" + namestring(n) + bytes([space]) + integer(offset) + integer(length)


def field(region_name, flags, fields):
    # Named fields (a NameSeg and its width in bits, PkgLength-coded
    # without counting itself) and reserved gaps (0x00, then the bits).
    body = namestring(region_name) + bytes([flags])
    for n, bits in fields:
        assert bits < 0x40
        body += (b"\x00" if n is None else seg(n)) + bytes([bits])
    return b"\x5B\x81" + pkg_length(len(body)) + body


def buffer(data):
    body = integer(len(data)) + data
    return b"\x11" + pkg_length(len(body)) + body


def io_port(port):
    # IO (Decode16, port, port, 0, 1): a small descriptor, type 8.
    return bytes([0x47, 0x01]) + struct.pack("<HH", port, port) + bytes([0x00, 0x01])


EMBEDDED_CONTROL = 3
ARG0 = b"\x68"
ARG1 = b"\x69"


def generic_register(space, width, offset, access, address):
    # A Generic Register descriptor (0x82, length 12) and the end tag:
    # the buffer a _CST state's register is (ACPI 6.5, 6.4.3.7, 8.4.1.1).
    return (bytes([0x82, 12, 0, space, width, offset, access]) + struct.pack("<Q", address)
            + bytes([0x79, 0x00]))


def cst_states():
    fixed, io, intel = 0x7F, 1, 1
    states = [
        (generic_register(fixed, intel, 1, 0, 0), 1, 1, 1000),
        (generic_register(fixed, intel, 2, 1, 0x10), 2, 50, 500),
        (generic_register(io, 8, 0, 1, 0x415), 3, 100, 100),
    ]
    return package([integer(len(states))] + [package([buffer(r), integer(t), integer(l), integer(p)]) for r, t, l, p in states])


def pss_states():
    # pss-1 (K157's P-states): three performance states - 2400, 1800 and
    # 800 MHz - each (frequency MHz, power mW, latency us, bus-master
    # latency us, control, status), as Intel's tables give them: the
    # control and status words are IA32_PERF_CTL's ratio (MHz / 100 in
    # bits 15:8).
    states = [(2400, 35000, 10, 10), (1800, 20000, 10, 10), (800, 6000, 10, 10)]
    return package([package([integer(f), integer(p), integer(l), integer(b), integer((f // 100) << 8), integer((f // 100) << 8)])
                    for f, p, l, b in states])


def tss_states():
    # tstates-apply-1 (K157's T-states): four throttling states, each
    # (percent, power mW, latency us, control, status) - the control
    # IA32_CLOCK_MODULATION's value: bit 4 on, the duty cycle in
    # eighths in bits 3:1 (0 for the full clock).
    states = [(100, 4000, 0), (75, 3000, 0x1C), (50, 2000, 0x18), (25, 1000, 0x14)]
    return package([package([integer(t), integer(p), integer(5), integer(c), integer(c)]) for t, p, c in states])


def pct():
    # _PCT: the control and status registers, both Intel's fixed hardware
    # (the MSRs): Register(FFixedHW, 0, 0, 0).
    fixed = 0x7F
    return package([buffer(generic_register(fixed, 0, 0, 0, 0)), buffer(generic_register(fixed, 0, 0, 0, 0))])


def cpc():
    # m7-power-1 (K157): _CPC revision 3, 23 entries (ACPI 6.5, 8.4.6.1).
    ffh = lambda msr: buffer(generic_register(0x7F, 64, 0, 4, msr))
    none = lambda: buffer(generic_register(0, 0, 0, 0, 0))
    i = integer
    return package([i(23), i(3), i(40), i(30), i(12), i(8),
                    ffh(0x771), ffh(0x774), ffh(0x774), ffh(0x774), none(), none(), i(0),
                    ffh(0xE7), ffh(0xE8), ffh(0x777), none(), i(1), none(), ffh(0x774), i(30), i(800), i(3000)])


def if_(predicate, body):
    return b"\xA0" + pkg_length(len(predicate) + len(body)) + predicate + body


def subtract(a, b, target):
    return b"\x74" + a + b + namestring(target)


def l_greater(a, b):
    return b"\x94" + a + b


def l_less(a, b):
    return b"\x95" + a + b


def l_and(a, b):
    return b"\x90" + a + b


def add(a, b):
    return b"\x72" + a + b + b"\x00"


def multiply(a, b):
    return b"\x77" + a + b + b"\x00"


ARG2 = b"\x6A"
# HID over I2C's _DSM GUID, as ToUUID lays it out.
HID_I2C_GUID = bytes.fromhex("F7F6DF3C67425545AD05B30A3D8938DE")


def i2c_serial_bus(address, speed, controller):
    """I2cSerialBusV2 (ADDRESS, ControllerInitiated, SPEED, 7-bit, CONTROLLER)."""
    d = bytearray([0x8E, 0, 0, 2, 0, 1, 0x02, 0, 0, 1, 6, 0])
    d += struct.pack("<IH", speed, address) + controller.encode() + b"\x00"
    d[1:3] = struct.pack("<H", len(d) - 3)
    return bytes(d)


def gpio_int(pin, controller):
    """GpioInt (Level, ActiveLow, ExclusiveAndWake, PullUp, 0, CONTROLLER) { PIN }."""
    d = bytearray([0x8C, 0, 0, 1, 0, 0, 0, 0x0A, 0, 1, 0, 0, 0, 0])
    pins_at = 23
    name_at = pins_at + 2
    d += struct.pack("<HBHH", pins_at, 0, name_at, name_at + len(controller) + 1) + b"\x00\x00"
    d += struct.pack("<H", pin) + controller.encode() + b"\x00"
    d[1:3] = struct.pack("<H", len(d) - 3)
    return bytes(d)


def memory32_fixed(base, length):
    """Memory32Fixed (ReadWrite, BASE, LENGTH)."""
    return bytes([0x86, 9, 0, 1]) + struct.pack("<II", base, length)


def interrupt(line, level=True, active_low=False):
    """Interrupt (ResourceConsumer, Level/Edge, ActiveHigh/Low, Exclusive) { LINE }."""
    flags = 1 | (0 if level else 2) | (4 if active_low else 0)
    return bytes([0x89, 6, 0, flags, 1]) + struct.pack("<I", line)


def gpio_int_edge_both(pin, controller):
    """GpioInt (Edge, ActiveBoth, Exclusive, PullNone, 0, CONTROLLER) { PIN }."""
    d = bytearray(gpio_int(pin, controller))
    d[7] = 0x05
    return bytes(d)


def pin_controllers():
    tpd = (name("_HID", string("SYNA0002")) + name("_CID", eisa_id("PNP0C50"))
           + name("_CRS", buffer(i2c_serial_bus(0x2C, 1000000, "\\_SB.I2CA") + gpio_int_edge_both(0x9, "\\_SB.GPO1") + b"\x79\x00"))
           + method("_DSM", 4, if_(b"\x93" + ARG0 + buffer(HID_I2C_GUID), if_(b"\x93" + ARG2 + integer(1), ret(integer(0x01)))) + ret(buffer(b"\x00"))))
    i2ca = device("I2CA", name("_HID", string("AMDI0010")) + name("_UID", integer(0))
                  + name("_CRS", buffer(memory32_fixed(0xFEDC2000, 0x1000) + interrupt(10) + b"\x79\x00")) + device("TPD2", tpd))
    gpo1 = device("GPO1", name("_HID", string("AMDI0030")) + name("_CRS", buffer(memory32_fixed(0xFED81500, 0x400) + interrupt(7, active_low=True) + b"\x79\x00")))
    communities = memory32_fixed(0xFDAF0000, 0x10000) + memory32_fixed(0xFDAE0000, 0x10000) + memory32_fixed(0xFDAC0000, 0x10000)
    gpo0 = device("GPO0", name("_HID", string("INT344B")) + name("_CRS", buffer(communities + interrupt(14, active_low=True) + b"\x79\x00")))
    gpo2 = device("GPO2", name("_HID", string("AMDI0030")) + method("_STA", 0, ret(integer(0))) + name("_CRS", buffer(memory32_fixed(0xFED82500, 0x400) + b"\x79\x00")))
    return scope("\\_SB", i2ca + gpo1 + gpo0 + gpo2)


def qword_memory(base, length):
    """QWordMemory (ResourceConsumer, PosDecode, MinFixed, MaxFixed,
    NonCacheable, ReadWrite, 0, BASE, BASE+LENGTH-1, 0, LENGTH)."""
    d = bytes([0x8A, 43, 0, 0, 0x0C, 0x01]) + struct.pack("<QQQQQ", 0, base, base + length - 1, 0, length)
    return d


def platform_devices(base):
    tpd = (name("_HID", string("SYNA0003")) + name("_CID", eisa_id("PNP0C50"))
           + name("_CRS", buffer(i2c_serial_bus(0x2C, 400000, "\\_SB.I2CF") + gpio_int_edge_both(0x9, "\\_SB.GPF0") + b"\x79\x00"))
           + method("_DSM", 4, if_(b"\x93" + ARG0 + buffer(HID_I2C_GUID), if_(b"\x93" + ARG2 + integer(1), ret(integer(0x01)))) + ret(buffer(b"\x00"))))
    amd = lambda n, crs: device(n, name("_HID", string("AMDI0030")) + name("_CRS", buffer(crs + b"\x79\x00")))
    gpf0 = amd("GPF0", qword_memory(base + 0x500, 0x400) + interrupt(5, level=False))
    i2cf = device("I2CF", name("_HID", string("AMDI0010")) + name("_UID", integer(5))
                  + name("_CRS", buffer(qword_memory(base + 0x2000, 0x1000) + interrupt(3, level=False) + b"\x79\x00")) + device("TPF0", tpd))
    gpf1 = amd("GPF1", qword_memory(base + 0x800, 0x400))
    gpr0 = amd("GPR0", memory32_fixed(0x100500, 0x400))
    gpk0 = amd("GPK0", memory32_fixed(0xFEC00500, 0x400))
    gph0 = amd("GPH0", memory32_fixed(0x90000500, 0x400))
    return scope("\\_SB", gpf0 + i2cf + gpf1 + gpr0 + gpk0 + gph0)


def touchpads():
    crs = i2c_serial_bus(0x15, 400000, "\\_SB.PCI0.I2C1") + gpio_int(0x55, "\\_SB.GPO0") + b"\x79\x00"
    # Method (_DSM, 4) { If (LEqual (Arg0, ToUUID (...))) { If (LEqual (Arg2, 1)) { Return (0x20) } } Return (Buffer () { 0 }) }
    dsm = if_(b"\x93" + ARG0 + buffer(HID_I2C_GUID), if_(b"\x93" + ARG2 + integer(1), ret(integer(0x20)))) + ret(buffer(b"\x00"))
    pad = lambda n, sta: device(n, name("_HID", string("ELAN0001")) + name("_CID", eisa_id("PNP0C50")) + name("_UID", integer(1))
                                + method("_STA", 0, ret(integer(sta))) + name("_CRS", buffer(crs)) + method("_DSM", 4, dsm))
    controller = (name("_ADR", integer(0x00150001))
                  + method("SSCN", 0, ret(package([integer(0x1B0), integer(0x1FB), integer(0x3E)])))
                  + method("FMCN", 0, ret(package([integer(0x6E), integer(0xD0), integer(0x3E)])))
                  + pad("TPD0", 0x0F) + pad("TPD1", 0))
    return scope("\\_SB.PCI0", device("I2C1", controller))


def variable_fan():
    # k243-sensors-1: Device (FAN1) { Name (_HID, EisaId ("PNP0C0B"))
    # Name (_FIF, Package { 0, 0, 1, 1 }) Name (_FPS, Package { 0,
    # Package { 0, 0xFFFFFFFF, 0, 0, 0 }, Package { 1, 1, 1200, 250,
    # 1000 }, Package { 2, 0xFFFFFFFF, 2400, 350, 2000 }, Package { 3, 0,
    # 4800, 450, 4000 } }) Name (LVL_, 0) Name (PSTA, 3)
    # Method (_FSL, 1) { Store (Arg0, LVL_) Notify (\_SB.FAN1, 0x80) }
    # Method (_FST) { If (LEqual (LVL_, 1)) { Return (Package { 0, 1,
    # 1150 }) } If (LEqual (LVL_, 3)) { Return (Package { 0, 3, 4750 }) }
    # Return (Package { 0, 0, 0 }) }
    # Method (_PS0) { Store (0, PSTA) } Method (_PS3) { Store (3, PSTA) } }
    none = 0xFFFFFFFF
    state = lambda control, trip, rpm, noise, mw: package([integer(control), integer(trip), integer(rpm), integer(noise), integer(mw)])
    fps = package([integer(0), state(0, none, 0, 0, 0), state(1, 1, 1200, 250, 1000), state(2, none, 2400, 350, 2000), state(3, 0, 4800, 450, 4000)])
    fsl = store(ARG0, "LVL_") + b"\x86" + namestring("\\_SB.FAN1") + integer(0x80)
    level_is = lambda n: b"\x93" + namestring("LVL_") + integer(n)
    fst = (if_(level_is(1), ret(package([integer(0), integer(1), integer(1150)])))
           + if_(level_is(3), ret(package([integer(0), integer(3), integer(4750)])))
           + ret(package([integer(0), integer(0), integer(0)])))
    return device("FAN1", name("_HID", eisa_id("PNP0C0B")) + name("_FIF", package([integer(0), integer(0), integer(1), integer(1)]))
                  + name("_FPS", fps) + name("LVL_", integer(0)) + name("PSTA", integer(3))
                  + method("_FSL", 1, fsl) + method("_FST", 0, fst)
                  + method("_PS0", 0, store(integer(0), "PSTA")) + method("_PS3", 0, store(integer(3), "PSTA")))


def build(tmp=None, crt=None, hot=None, psv=None, ac0=None, battery=None, ac=None, ec=None, lid_closes_after=None, device_power=None, cst=None, pss=None, tss=None, pts=None, drain=None, touchpad=None, pins=None, backlight=None, platform=None, tz_notify=None, cpc_=None, psd=None, fan_levels=None):
    sb = b""
    if backlight:
        # Device (GFX0) { Name (_ADR, 0x00020000)  Device (LCD0) {
        # Name (_ADR, 0x400) Name (BLVL, 70) Name (_BCL, Package {...})
        # Method (_BCM, 1) { Store (Arg0, BLVL) }
        # Method (_BQC) { Return (BLVL) } } }
        bcl = package([integer(v) for v in (100, 40, 10, 20, 40, 70, 100)])
        lcd = (name("_ADR", integer(0x400)) + name("BLVL", integer(70)) + name("_BCL", bcl)
               + method("_BCM", 1, store(ARG0, "BLVL")) + method("_BQC", 0, ret(namestring("BLVL"))))
        sb += device("GFX0", name("_ADR", integer(0x00020000)) + device("LCD0", lcd))
    if cst or pss or tss or cpc_:
        cpu = name("_HID", string("ACPI0007")) + name("_UID", integer(0))
        if cst:
            cpu += name("_CST", cst_states())
        if pss:
            # pss-1: _PCT, _PSS, and _PPC a method saying 1 - the
            # firmware allows only from the second state down (as on
            # battery).
            cpu += name("_PCT", pct()) + name("_PSS", pss_states()) + method("_PPC", 0, ret(integer(1)))
            # cpu-notify-1: Method (NTFY, 1) { Notify (\_SB.CPX0, Arg0) }
            # - what a firmware's GPE or _Qxx method does when the
            # processor's _PPC (0x80) or _CST (0x81) changed; the host
            # test runs it.
            cpu += method("NTFY", 1, b"\x86" + namestring("\\_SB.CPX0") + ARG0)
            if psd:
                # m7-power-1: Package { Package { 5, 0, domain 0, SW_ALL, 2 } }
                cpu += name("_PSD", package([package([integer(5), integer(0), integer(0), integer(0xFC), integer(2)])]))
        if tss:
            # tstates-apply-1: _PTC (the MSRs, as _PCT), _TSS, and _TPC
            # a method saying 1 - the full clock not allowed.
            cpu += name("_PTC", pct()) + name("_TSS", tss_states()) + method("_TPC", 0, ret(integer(1)))
        if cpc_:
            cpu += name("_CPC", cpc())
        sb += device("CPX0", cpu)
    if device_power:
        # devpower-2: a PCI function's ACPI companion (_ADR 5.0) with
        # _PS0/_PS3 that record the state in PSTA, a wake GPE (_PRW:
        # GPE 0x0E, from S3 at most) and _PSW, which records what it was
        # told in WAKE; and a lid that wakes from S4 (GPE 0x0D).
        sb += device("PWR1", name("_ADR", integer(0x00050000)) + name("PSTA", integer(0)) + name("WAKE", integer(0))
                     + method("_PS0", 0, store(integer(0), "PSTA"))
                     + method("_PS3", 0, store(integer(3), "PSTA"))
                     + name("_PRW", package([integer(0x0E), integer(3)]))
                     + method("_PSW", 1, store(ARG0, "WAKE")))
        if lid_closes_after is None:
            sb += device("LID1", name("_HID", eisa_id("PNP0C0D")) + method("_LID", 0, ret(integer(1)))
                         + name("_PRW", package([integer(0x0D), integer(4)])))
    if tz_notify is not None and lid_closes_after is None:
        # m7-power-1 (K17): Method (_LID) { Increment (LCNT); If (LEqual
        # (LCNT, N)) { Store (C, \_TZ.TZ00.TMPV) Notify (\_TZ.TZ00,
        # 0x80) } Return (1) } - the lid stays open; its readings (every
        # 2 s, power's general look) are the clock of the zone's change.
        reading, warm = tz_notify
        count = b"\x75" + namestring("LCNT")
        warmer = store(dk(warm), "\\_TZ.TZ00.TMPV") + b"\x86" + namestring("\\_TZ.TZ00") + integer(0x80)
        sb += device("LID0", name("_HID", eisa_id("PNP0C0D")) + name("LCNT", integer(0))
                     + method("_LID", 0, count + if_(b"\x93" + namestring("LCNT") + integer(reading), warmer) + ret(integer(1))))
    if lid_closes_after is not None:
        # Method (_LID) { Increment (LCNT); If (LGreater (LCNT, N)) {
        # Return (0) } Return (1) }
        count = b"\x75" + namestring("LCNT")
        test = b"\x94" + namestring("LCNT") + integer(lid_closes_after)
        closed = ret(integer(0))
        if_op = b"\xA0" + pkg_length(len(test) + len(closed)) + test + closed
        sb += device("LID0", name("_HID", eisa_id("PNP0C0D")) + name("LCNT", integer(0))
                     + method("_LID", 0, count + if_op + ret(integer(1))))
    tz = b""
    if ec:
        sb += device("EC0", name("_HID", eisa_id("PNP0C09"))
                     + name("_CRS", buffer(io_port(0x62) + io_port(0x66) + b"\x79\x00"))
                     + name("_GPE", integer(0x17))
                     + name("ECOK", integer(0))
                     + name("QHIT", integer(0))
                     + region("ECOR", EMBEDDED_CONTROL, 0, 0xFF)
                     # ByteAcc (1), Lock (0x10), Preserve.
                     + field("ECOR", 0x11, [("TMPC", 8), (None, 8), ("BRMC", 16)])
                     + method("_REG", 2, store(ARG1, "ECOK"))
                     + method("_Q50", 0, store(integer(1), "QHIT")))
    if tmp is not None or ec:
        sb += power_resource("PFAN", 0, 0,
                             name("FONN", integer(0))
                             + method("_STA", 0, ret(namestring("FONN")))
                             + method("_ON", 0, store(integer(1), "FONN"))
                             + method("_OFF", 0, store(integer(0), "FONN")))
        sb += device("FAN0", name("_HID", eisa_id("PNP0C0B")) + name("_PR0", package([namestring("\\_SB.PFAN")])))
        if ec:
            # Celsius from the EC, into tenths of a kelvin.
            temperature = method("_TMP", 0, ret(add(multiply(namestring("\\_SB.EC0.TMPC"), integer(10)), integer(2732))))
        elif tz_notify is not None:
            # m7-power-1: the temperature the lid's reading moves.
            temperature = name("TMPV", dk(tmp)) + method("_TMP", 0, ret(namestring("TMPV")))
        else:
            temperature = name("_TMP", dk(tmp))
        if tz_notify is not None:
            # _TZP 600: read every 60 s unless notified; the passive
            # formula's constants (journal 1065's proposal for this boot).
            zone = temperature + name("_TZP", integer(600)) + name("_TSP", integer(20)) + name("_TC1", integer(4)) + name("_TC2", integer(3))
        else:
            zone = temperature + name("_TSP", integer(100))
        if crt is not None:
            zone += name("_CRT", dk(crt))
        if hot is not None:
            # _HOT (sysinfo-thermal-1): the trip at which sleeping is
            # wise - only read and told (sysinfo), logged by power.
            zone += name("_HOT", dk(hot))
        if psv is not None:
            zone += name("_PSV", dk(psv))
        if fan_levels:
            sb += variable_fan()
            zone += (name("_AC0", dk(60)) + name("_AL0", package([namestring("\\_SB.FAN1")]))
                     + name("_AC1", dk(45)) + name("_AL1", package([namestring("\\_SB.FAN1")])))
        elif ac0 is not None:
            zone += name("_AC0", dk(ac0)) + name("_AL0", package([namestring("\\_SB.FAN0")]))
        tz = scope("\\_TZ", thermal_zone("TZ00", zone))
    if battery is not None:
        state, remaining, full, rate = battery
        bif = package([integer(0), integer(50000), integer(full), integer(1), integer(11100), integer(full // 10), integer(full // 20),
                       integer(1), integer(1), string("FAKE1"), string("0001"), string("LION"), string("TheTaaJ")])
        if ec:
            # _BST as firmware writes it: a package whose remaining
            # capacity is stored from the EC at each call - Store
            # (\_SB.EC0.BRMC, Index (PBST, 2)); Return (PBST). (A name
            # inside a Package is a reference, not read.)
            index = b"\x88" + namestring("PBST") + integer(2) + b"\x00"
            bst = (name("PBST", package([integer(state), integer(rate), integer(0), integer(11100)]))
                   + method("_BST", 0, b"\x70" + namestring("\\_SB.EC0.BRMC") + index + ret(namestring("PBST"))))
        elif drain:
            # battery-trip-1: Method (_BST) { If (LGreater (BREM, FLOOR))
            # { Subtract (BREM, MWH, BREM) } If (LAnd (BTPV, LLess (BREM,
            # BTPV))) { Notify (\_SB.BAT0, 0x80) Store (0, BTPV) }
            # Store (BREM, Index (PBST, 2)) Return (PBST) }, and
            # Method (_BTP, 1) { Store (Arg0, BTPV) }.
            step, floor = drain
            index = b"\x88" + namestring("PBST") + integer(2) + b"\x00"
            body = (if_(l_greater(namestring("BREM"), integer(floor)), subtract(namestring("BREM"), integer(step), "BREM"))
                    + if_(l_and(namestring("BTPV"), l_less(namestring("BREM"), namestring("BTPV"))),
                          b"\x86" + namestring("\\_SB.BAT0") + integer(0x80) + store(integer(0), "BTPV"))
                    + b"\x70" + namestring("BREM") + index + ret(namestring("PBST")))
            bst = (name("PBST", package([integer(state), integer(rate), integer(0), integer(11100)]))
                   + name("BREM", integer(remaining)) + name("BTPV", integer(0))
                   + method("_BST", 0, body) + method("_BTP", 1, store(ARG0, "BTPV")))
        else:
            bst = name("_BST", package([integer(state), integer(rate), integer(remaining), integer(11100)]))
        sb += device("BAT0", name("_HID", eisa_id("PNP0C0A")) + name("_UID", integer(1)) + name("_STA", integer(0x1F)) + name("_BIF", bif) + bst)
    if ac is not None:
        sb += device("ADP0", name("_HID", string("ACPI0003")) + name("_PSR", integer(ac)))
    body = (scope("\\_SB", sb) if sb else b"") + tz
    if touchpad:
        body += touchpads()
    if pins:
        body += pin_controllers()
    if platform is not None:
        body += platform_devices(platform)
    if pts:
        body += name("\\PTSA", integer(0xFF)) + method("\\_PTS", 1, store(b"\x68", "\\PTSA"))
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
        elif k == "--drain":
            kw["drain"] = tuple(int(x) for x in v.split(","))
        elif k == "--ac":
            kw["ac"] = int(v)
        elif k == "--ec":
            kw["ec"] = int(v)
        elif k == "--device-power":
            kw["device_power"] = int(v)
        elif k == "--cst":
            kw["cst"] = int(v)
        elif k == "--pss":
            kw["pss"] = int(v)
        elif k == "--tss":
            kw["tss"] = int(v)
        elif k == "--psd":
            kw["psd"] = int(v)
        elif k == "--cpc":
            kw["cpc_"] = int(v)
        elif k == "--touchpad":
            kw["touchpad"] = int(v)
        elif k == "--pins":
            kw["pins"] = int(v)
        elif k == "--platform":
            kw["platform"] = int(v, 0)
        elif k == "--pts":
            kw["pts"] = int(v)
        elif k == "--backlight":
            kw["backlight"] = int(v)
        elif k == "--tz-notify":
            reading, warm = v.split(",")
            kw["tz_notify"] = (int(reading), float(warm))
        elif k == "--fan-levels":
            kw["fan_levels"] = int(v)
        elif k == "--lid-closes-after":
            kw["lid_closes_after"] = int(v)
        else:
            kw[k[2:]] = float(v)
    with open(out, "wb") as f:
        f.write(build(**kw))


if __name__ == "__main__":
    main(sys.argv)
