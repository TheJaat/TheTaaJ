#!/bin/sh
# fuzz.sh - the parsers of untrusted input fuzzed on the host (K189,
# journal entry 162): fuzz/src/bin/*.rs, one target each, built with
# LLVM's coverage hooks and LLVM's libFuzzer - no crate from outside.
#
#   tools/fuzz.sh build             builds every target
#   tools/fuzz.sh run [SECONDS] [TARGET...]
#                                   each target (default: all) for
#                                   SECONDS (default 60), one after
#                                   another, FUZZ_JOBS processes each
#   tools/fuzz.sh list              the targets
#
# What each target found to be interesting is kept between runs in
# build/fuzz/corpus/TARGET, so a run goes on where the last one stopped.
# An input that crashes a target (a panic: an index out of range, an
# overflow, an unwrap) is written to build/fuzz/crashes/TARGET/ and the
# run says so and fails. A crash found is fixed in the parser, with a
# host test of that input beside the parser's other tests (K104's way).
#
# libFuzzer: libclang_rt.fuzzer-x86_64.a, from FUZZER_LIB, else from the
# project's LLVM 18.1.3 (~/opt/llvm-18.1.3), else from the host's clang
# (`clang -print-file-name`; Ubuntu: apt install libclang-rt-dev).
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT/fuzz" || exit 1
TRIPLE=x86_64-unknown-linux-gnu
OUT=$ROOT/build/fuzz
BIN=$ROOT/fuzz/target/$TRIPLE/release

targets() { ls src/bin | sed -n 's/\.rs$//p'; }

library() {
    for lib in ${FUZZER_LIB:-} "$HOME"/opt/llvm-18.1.3/usr/lib/llvm-*/lib/clang/*/lib/linux/libclang_rt.fuzzer-x86_64.a \
               "$(clang -print-file-name=libclang_rt.fuzzer-x86_64.a 2>/dev/null)"; do
        [ -f "$lib" ] && { echo "$lib"; return 0; }
    done
    echo "fuzz: no libFuzzer (libclang_rt.fuzzer-x86_64.a): set FUZZER_LIB, or apt install libclang-rt-dev" >&2
    return 1
}

build() {
    lib=$(library) || exit 1
    # sancov: a counter on every branch, the table of where they are, and
    # the comparisons' operands - what libFuzzer steers by (the flags
    # `cargo fuzz` gives). With --target, they reach the targets and the
    # parsers' crates, not build scripts.
    RUSTFLAGS="-C passes=sancov-module -C llvm-args=-sanitizer-coverage-level=4 \
-C llvm-args=-sanitizer-coverage-inline-8bit-counters -C llvm-args=-sanitizer-coverage-pc-table \
-C llvm-args=-sanitizer-coverage-trace-compares -C link-arg=$lib -C link-arg=-lstdc++ --cfg fuzzing" \
        cargo build --release --quiet --target $TRIPLE --bins
}

# A target's first inputs, when its corpus is empty: what the build
# already has - real programs, QEMU's own device tree, the TCP test's
# frames - so the fuzzer starts from valid input, not from nothing (an
# ELF file is refused below 64 bytes, and libFuzzer's first inputs are
# a few bytes long).
seed() { # seed TARGET DIR
    case $1 in
    elf)
        for f in "$ROOT"/user/target/*-none*/release/* "$ROOT"/build/c/*; do
            [ -f "$f" ] && [ ! -x "$f.d" ] && [ "$(head -c 4 "$f" | od -An -tx1 | tr -d ' ')" = 7f454c46 ] &&
                [ "$(stat -c %s "$f")" -lt 65536 ] && cp "$f" "$2/$(basename "$(dirname "$(dirname "$f")")")-$(basename "$f")"
        done 2>/dev/null
        ;;
    png | jpeg)
        # The image crate's own test pictures (K122): every PNG colour
        # type and interlacing, JPEG baseline and progressive.
        ext=$1; [ "$ext" = jpeg ] && ext=jpg
        cp "$ROOT"/image/testdata/*."$ext" "$2"/ 2>/dev/null
        ;;
    pattern)
        # Patterns of every kind the editor takes (edit-8), each with a
        # line after a zero byte - and the pathological ones.
        n=0
        for p in 'a|ab' '(\w+) (\d+)$' '[[:alpha:]]+?' '^(a*)*b' '(a|aa){2,5}' '\bcat\B' '[^a-z0-9-]' 'x{3,}y?' '(?:(a)|b)*c'; do
            printf '%s\0aaa cat ab 12 xxxy b' "$p" > "$2/seed-$n"; n=$((n + 1))
        done
        # Unicode (edit-9): properties, scripts, non-ASCII words, digits
        # and spaces; and raw bytes (not UTF-8: each from 0x80 up one of
        # the target's ODD characters).
        for p in '\p{Greek}+' '\P{L}+' '\pN' '[\p{Devanagari}\s]+' '\w+\b' '\d{2,}' '\S+' '[^\p{Latin}]' '\p{Lu}\p{Ll}*'; do
            printf '%s\0naïve αβγ नमस्ते १२ ٤٥ 日本\302\240x\343\200\200y ẞ' "$p" > "$2/seed-$n"; n=$((n + 1))
        done
        printf '\\w+\0\200\205\206\207 \211\214\215 \377' > "$2/seed-$n"
        ;;
    avi)
        # Films the video player's test makes (video-1): with sound and
        # an index, and without either - small, so the fuzzer is quick.
        python3 -I "$ROOT/tools/make-test-avi.py" "$2/sound.avi" --width 16 --height 16 --fps 10 --seconds 0.3 > /dev/null
        python3 -I "$ROOT/tools/make-test-avi.py" "$2/silent.avi" --width 24 --height 8 --fps 25 --seconds 0.2 --no-sound --no-index > /dev/null
        ;;
    mp4)
        # The aac crate's MP4 test files: plain, gapless (moov first,
        # an edit list) and fragmented (k238-fmp4-1: moofs after moov).
        cp "$ROOT"/aac/testdata/*.m4a "$2"/ 2>/dev/null
        ;;
    flac)
        # The FLAC decoder's test files (K238): every subframe type,
        # 8, 16 and 24 bits, mono and stereo.
        cp "$ROOT"/flac/testdata/*.flac "$2"/ 2>/dev/null
        ;;
    wav)
        # One file of each encoding the wav crate reads (sound-5): 16-bit
        # PCM with a LIST chunk, 8-bit, 24-bit and float in extensible
        # chunks, A-law and mu-law.
        python3 -I - "$2" <<'WAV' 2>/dev/null
import struct, sys
def wav(name, tag, bits, channels, extensible, extra=b""):
    block = bits // 8 * channels
    fmt = struct.pack("<HHIIHH", 0xFFFE if extensible else tag, channels, 8000, 8000 * block, block, bits)
    if extensible:
        fmt += struct.pack("<HHI", 22, bits, 3) + struct.pack("<H", tag) + bytes([0, 0, 0, 0, 0x10, 0, 0x80, 0, 0, 0xAA, 0, 0x38, 0x9B, 0x71])
    data = bytes((n * 37) & 0xFF for n in range(block * 16))
    chunks = b"fmt " + struct.pack("<I", len(fmt)) + fmt + extra + b"data" + struct.pack("<I", len(data)) + data
    open(f"{sys.argv[1]}/{name}.wav", "wb").write(b"RIFF" + struct.pack("<I", 4 + len(chunks)) + b"WAVE" + chunks)
wav("pcm16", 1, 16, 2, False, b"LIST\x03\0\0\0abc\0")
wav("pcm8", 1, 8, 1, False)
wav("pcm24", 1, 24, 2, True)
wav("float32", 3, 32, 2, True)
wav("float64", 3, 64, 1, False)
wav("alaw", 6, 8, 1, False)
wav("mulaw", 7, 8, 1, True)
WAV
        ;;
    aml_eval)
        # aml-fuzz-1: every fake-ssdt table in devices/testdata (batteries,
        # C/P/T-states, an EC, a lid, thermal zones, device power) and
        # QEMU's DSDT shape from acpi_aml.
        for t in "$ROOT"/devices/testdata/*.aml; do
            cp "$t" "$2/$(basename "$t" .aml)"
        done
        ;;
    acpi_battery)
        # battery-trip-1: fake-ssdt's batteries - one that notifies at
        # its trip (devices/testdata), one discharging, one charging.
        for t in ssdt-battery-trip ssdt-battery-discharging ssdt-battery-charging; do
            cp "$ROOT/devices/testdata/$t.aml" "$2/$t"
        done
        ;;
    i2c_hid)
        # i2c-hid-1: fake-ssdt's touchpad under its I2C controller.
        cp "$ROOT/devices/testdata/ssdt-touchpad.aml" "$2/ssdt-touchpad"
        ;;
    touchpad)
        # i2c-hid-1: a precision touchpad's descriptor (two fingers, the
        # count and the button, report 1) with Microsoft's Device
        # Configuration (Input Mode, report 3), padded to whole 16-byte
        # steps with harmless globals; then two reports, one finger
        # moving, and an empty one (lifted).
        python3 -I -c '
import sys
finger = bytes.fromhex("050d0922a102150025017501950109478102094281029506810375089501250509518102050175102 6ff0f0930810226ff07093181 02c0".replace(" ", ""))
pad = bytes.fromhex("050d0905a1018501") + finger + finger + bytes.fromhex("050d0954257f950175088102050909012501750195018102950781 03c0".replace(" ", ""))
config = bytes.fromhex("050d090ea101850309 22a1020952150025 0a75089501b102c00922a10009570958750195022501b1029506b103c0c0".replace(" ", ""))
d = pad + config
d += b"\x34" * ((-len(d)) % 16)
def piece(r):
    return bytes([len(r)]) + r
def report(x, touching):
    one = bytes([0b11 if touching else 0b01, 3]) + x.to_bytes(2, "little") + (500).to_bytes(2, "little")
    return bytes([1]) + one + bytes(6) + bytes([1 if touching else 0, 0])
data = bytes([len(d) // 16]) + d + piece(report(1000, True)) + piece(report(1100, True)) + piece(report(1100, False))
open(sys.argv[1] + "/pad", "wb").write(data)' "$2"
        ;;
    throttle_table)
        # tstates-apply-1: fake-ssdt's _TSS (100, 75, 50, 25 % in
        # eighths) on an Intel CPU with clock modulation, _TPC 1; and
        # sixteenths with the extended duty cycle, _TPC 2.
        python3 -I -c '
import struct, sys
def table(first, states):
    return bytes([first]) + b"".join(struct.pack("<IIII", p, c, 5, 1000) for p, c in states)
open(sys.argv[1] + "/eighths", "wb").write(table(0x13, [(100, 0), (75, 0x1C), (50, 0x18), (25, 0x14)]))
open(sys.argv[1] + "/sixteenths", "wb").write(table(0x27, [(100, 0), (93, 0x1F), (50, 0x18), (6, 0x11)]))' "$2"
        ;;
    devicetree)
        qemu-system-aarch64 -machine virt,dumpdtb="$2/virt.dtb" -cpu cortex-a57 -nographic > /dev/null 2>&1
        qemu-system-aarch64 -machine virt,dumpdtb="$2/virt-smp4.dtb" -cpu cortex-a57 -smp 4 -m 1G -nographic > /dev/null 2>&1
        ;;
    net_wire)
        # Frames from the TCP test's packet file (tcp-test.sh), if built.
        python3 -I - "$ROOT/build/tcp64.log.pcap" "$2" <<'PCAP' 2>/dev/null
import struct, sys
data = open(sys.argv[1], "rb").read()
at, n = 24, 0
while at + 16 <= len(data) and n < 40:
    size = struct.unpack("<I", data[at + 8:at + 12])[0]
    if n % 25 == 0 or size < 80:
        open(f"{sys.argv[2]}/frame-{n}", "wb").write(data[at + 16:at + 16 + size])
    at += 16 + size
    n += 1
PCAP
        ;;
    usb_net)
        # usbnet-2: an NCM block of two frames (chooser 0), and a
        # phone's NTB parameters (chooser 1, capabilities 0x20).
        python3 -I -c '
import struct, sys
frames = [bytes(range(60)), bytes(range(100))]
block = bytearray(400)
block[0:12] = b"NCMH" + struct.pack("<HHHH", 12, 0, len(block), 12)
block[12:32] = b"NCM0" + struct.pack("<HHHHHHHH", 20, 0, 100, 60, 200, 100, 0, 0)
block[100:160] = frames[0]
block[200:300] = frames[1]
open(sys.argv[1] + "/ntb", "wb").write(bytes([0]) + bytes(block))
answer = struct.pack("<HHIHHHHIHHHH", 28, 1, 16384, 4, 0, 4, 0, 16384, 4, 0, 4, 0)
open(sys.argv[1] + "/parameters", "wb").write(bytes([1, 0x20]) + answer)
# usbnet-3: an RNDIS initialize answer as QEMU gives it (chooser 5), two packets
# (chooser 6).
init = struct.pack("<13I", 0x80000002, 52, 1, 0, 1, 0, 1, 0, 1, 1580, 0, 0, 0)
open(sys.argv[1] + "/rndis-init", "wb").write(bytes([5]) + init)
pkts = b"".join(struct.pack("<11I", 1, 44 + len(f), 36, len(f), 0, 0, 0, 0, 0, 0, 0) + f for f in frames)
open(sys.argv[1] + "/rndis-packets", "wb").write(bytes([6]) + pkts)' "$2"
        ;;
    acpi_aml)
        # QEMU's DSDT as acpi/src/tests.rs makes it: a scope, a device,
        # Name (\_S5, Package (4) { Zero, Zero, Zero, Zero }), a method.
        python3 -I -c '
import struct, sys
body = bytes([0x10, 0x0B]) + b"\\_SB_" + bytes([0x5B, 0x82, 0x05]) + b"PCI0" + bytes([0x0D]) + b"_S5_?" + bytes([0])
body += bytes([0x08]) + b"\\_S5_" + bytes([0x12, 0x06, 0x04, 0, 0, 0, 0])
body += bytes([0x14, 0x08]) + b"_PTS" + bytes([0x01, 0xA3])
table = b"DSDT" + struct.pack("<I", 36 + len(body)) + bytes(28) + body
open(sys.argv[1], "wb").write(table)' "$2/qemu-dsdt"
        ;;
    bt_link)
        # bt-3: a link message carrying an event (chooser 0); an ACL
        # packet of 1028 bytes over two transfers, then a short one
        # (chooser 1); Command Complete in 16-byte packets (chooser 2).
        python3 -I -c '
import struct, sys
event = bytes([0x0E, 4, 1, 0x03, 0x0C, 0])
open(sys.argv[1] + "/event", "wb").write(bytes([0, 4, 7, 4]) + struct.pack("<H", len(event)) + event)
acl = struct.pack("<HH", 0x2040, 1024) + bytes(range(256)) * 4
small = struct.pack("<HH", 0x2041, 3) + bytes([1, 2, 3])
tail = acl[1024:] + small
pieces = bytes([0x80]) + acl[:1024] + bytes([len(tail)]) + tail
open(sys.argv[1] + "/acl", "wb").write(bytes([1]) + pieces)
open(sys.argv[1] + "/events", "wb").write(bytes([2]) + bytes([0x0E, 4, 1, 0x03, 0x0C, 0]) + bytes(10))' "$2"
        ;;
    bt_l2cap)
        # bt-4: a classic link up (0), a peer's connection request to SDP
        # in an ACL packet (2), its configuration request; then time
        # passing (3), the link encrypted (4), a channel asked for (5).
        python3 -I -c '
import struct, sys
def signal(code, ident, data):
    return struct.pack("<BBH", code, ident, len(data)) + data
def acl(payload, cid=1):
    frame = struct.pack("<HH", len(payload), cid) + payload
    return bytes([2, 0, 2, len(frame)]) + frame
connect = signal(2, 1, struct.pack("<HH", 1, 0x40))
configure = signal(4, 2, struct.pack("<HH", 0x40, 0) + bytes([1, 2, 0x80, 0x02]))
steps = bytes([0, 0]) + acl(connect) + acl(configure) + bytes([3, 60, 4, 4, 5, 0, 1, 0])
open(sys.argv[1] + "/sdp", "wb").write(steps)
le = bytes([0, 4]) + acl(bytes([1, 3, 0, 0x2D, 16, 7, 7]), cid=6) + acl(signal(0x14, 1, bytes(10)), cid=5)
open(sys.argv[1] + "/le", "wb").write(le)' "$2"
        ;;
    bt_sdp)
        # bt-sdp-1: a HID mouse's record as elements (chooser 0), as an
        # answer (1), and as an answer in two pieces with a continuation
        # state between them (2).
        python3 -I -c '
import struct, sys
def el(kind, data, fixed=True):
    sizes = {1: 0, 2: 1, 4: 2, 8: 3, 16: 4}
    if fixed and len(data) in sizes:
        return bytes([kind << 3 | sizes[len(data)]]) + data
    return bytes([kind << 3 | 5, len(data)]) + data
seq = lambda *items: el(6, b"".join(items), False)
u16 = lambda v: el(1, struct.pack(">H", v))
u8 = lambda v: el(1, bytes([v]))
uuid = lambda v: el(3, struct.pack(">H", v))
text = lambda b: el(4, b, False)
boolean = lambda b: bytes([5 << 3, b])
mouse = bytes.fromhex("05010902a1010901a100050919012903150025019503750181029501750581010501093009311581257f750895028106c0c0")
record = seq(u16(1), seq(uuid(0x1124)), u16(4), seq(seq(uuid(0x100), u16(0x11)), seq(uuid(0x11))),
             u16(0xD), seq(seq(seq(uuid(0x100), u16(0x13)), seq(uuid(0x11)))), u16(0x100), text(b"Mouse"),
             u16(0x202), u8(0x80), u16(0x206), seq(seq(u8(0x22), text(mouse))), u16(0x20E), boolean(1))
answer = seq(record)
open(sys.argv[1] + "/elements", "wb").write(bytes([0]) + answer)
open(sys.argv[1] + "/record", "wb").write(bytes([1]) + answer)
cut = 60
first = bytes([1 | 1 << 6]) + answer[:cut] + bytes([0xC0])
second = bytes([1]) + answer[cut:]
open(sys.argv[1] + "/pieces", "wb").write(bytes([2, len(first)]) + first + bytes([len(second)]) + second)' "$2"
        ;;
    bt_adv)
        # bt-adv-1: a keyboard's advertisement (flags, appearance, the HID
        # service), its scan response (its name, with an escape in it),
        # and an extended inquiry result with a name.
        python3 -I -c '
import sys
def adv(kind, atype, addr, data, rssi):
    return bytes([0, 1, kind, atype]) + addr + bytes([len(data)]) + data + bytes([rssi & 0xFF])
k = bytes([1, 2, 3, 4, 5, 6])
ad1 = bytes([2, 1, 6, 3, 0x19, 0xC1, 0x03, 3, 3, 0x12, 0x18])
rsp = bytes([10, 9]) + b"Kbd\x1b[2J\xe2\x80\xae"
eir = bytes([1, 6, 5, 4, 3, 2, 1, 1, 0, 0x40, 0x25, 0, 0, 0, 0xC0]) + bytes([5, 9]) + b"Keys"
pieces = [adv(0, 0, k, ad1, -40), adv(4, 0, k, rsp, -41), bytes([3]) + eir]
open(sys.argv[1] + "/keyboard", "wb").write(b"".join(bytes([len(p)]) + p for p in pieces))' "$2"
        ;;
    midi)
        # k242-midi-3: a song using what the synthesizer plays - a
        # program, RPN 0 and 2, the wheel, both pressures, the reverb
        # send, the pedal, a bend, a drum - in running status too.
        python3 -I -c '
import sys
events = bytes([0, 0xC0, 72, 0, 0xB0, 101, 0, 0, 100, 0, 0, 6, 12, 0, 91, 100, 0, 1, 64, 0, 64, 127,
                0, 0x90, 69, 100, 0, 72, 90, 10, 0xD0, 80, 10, 0xA0, 69, 60, 20, 0xE0, 0, 0x60,
                0, 0x99, 36, 120, 0x60, 0x80, 69, 0, 0, 72, 0, 0, 0xB0, 64, 0, 0, 121, 0, 0, 0xFF, 0x2F, 0])
song = b"MThd" + (6).to_bytes(4, "big") + bytes([0, 0, 0, 1, 0, 96]) + b"MTrk" + len(events).to_bytes(4, "big") + events
open(sys.argv[1] + "/controls.mid", "wb").write(song)' "$2"
        ;;
    http)
        printf 'GET /index.html HTTP/1.1\r\nHost: 10.0.2.15\r\nContent-Length: 0\r\n\r\n' > "$2/get"
        ;;
    usb_audio)
        # k240-uac2-1: QEMU's usb-audio (UAC1) with a 10.14 feedback
        # value after it, and a UAC2 DAC (a clock 0x29, two settings,
        # feedback) with its clock's RANGE answer - the configuration
        # padded to a multiple of 4, its length/4 the first byte.
        python3 -I -c '
import struct, sys
def total(c):
    c[2:4] = struct.pack("<H", len(c)); return bytes(c)
def seed(name, config, answer, high):
    config = config + bytes(-len(config) % 4)
    open(sys.argv[1] + "/" + name, "wb").write(bytes([len(config) // 4 | (0x80 if high else 0)]) + config + answer)
q = [9, 2, 0, 0, 2, 1, 0, 0xC0, 0x32, 9, 4, 0, 0, 0, 1, 1, 0, 0, 9, 0x24, 1, 0, 1, 0x27, 0, 1, 1,
     12, 0x24, 2, 1, 1, 1, 0, 2, 3, 0, 0, 0, 9, 0x24, 6, 2, 1, 1, 3, 0, 0, 9, 0x24, 3, 3, 1, 3, 0, 2, 0,
     9, 4, 1, 0, 0, 1, 2, 0, 0, 9, 4, 1, 1, 1, 1, 2, 0, 0, 7, 0x24, 1, 1, 1, 1, 0,
     11, 0x24, 2, 1, 2, 2, 16, 1, 0x80, 0xBB, 0, 9, 5, 1, 9, 0xC0, 0, 1, 0, 0, 7, 0x25, 1, 0, 0, 0, 0]
seed("uac1", total(q), bytes([0, 0, 0x0C]), False)
d = [9, 2, 0, 0, 2, 1, 0, 0x80, 50, 8, 0x0B, 0, 2, 1, 0, 0x20, 0, 9, 4, 0, 0, 0, 1, 1, 0x20, 0,
     9, 0x24, 1, 0, 2, 8, 0x40, 0, 0, 8, 0x24, 0x0A, 0x29, 3, 7, 0, 0,
     17, 0x24, 2, 2, 1, 1, 0, 0x29, 2, 3, 0, 0, 0, 0, 0, 0, 0,
     12, 0x24, 3, 4, 1, 3, 0, 2, 0x29, 0, 0, 0, 9, 4, 1, 0, 0, 1, 2, 0x20, 0]
for alt, sub, bits, packet in [(1, 4, 24, 64), (2, 2, 16, 32)]:
    d += [9, 4, 1, alt, 2, 1, 2, 0x20, 0, 16, 0x24, 1, 2, 0, 1, 1, 0, 0, 0, 2, 3, 0, 0, 0, 0,
          6, 0x24, 2, 1, sub, bits, 7, 5, 1, 5, packet, 0, 1, 8, 0x25, 1, 0, 0, 0, 0, 0, 7, 5, 0x81, 0x11, 4, 0, 4]
rng = struct.pack("<H", 3) + struct.pack("<9I", 44100, 44100, 0, 48000, 48000, 0, 88200, 192000, 88200)
seed("uac2", total(d), rng, True)
seed("uac2-feedback", total(d), struct.pack("<I", 6 << 16), True)' "$2"
        ;;
    audio_latency)
        # k239-lead-1: a LATENCY answer as the driver writes it (playing,
        # a 10 ms lead grown to 30, 2 underruns, 4-11 ms ahead, 8 on
        # average, 97 pieces), and the last sound's with none measured.
        python3 -I -c '
import struct, sys
open(sys.argv[1] + "/playing", "wb").write(bytes([1]) + struct.pack("<7I", 10000, 30000, 2, 4000, 11000, 8000, 97))
open(sys.argv[1] + "/none", "wb").write(bytes([0]) + struct.pack("<7I", 10000, 10000, 0, 0, 0, 0, 0))' "$2"
        ;;
    esac
}

case ${1:-} in
build)
    build
    ;;
list)
    targets
    ;;
run)
    seconds=${2:-60}
    shift $(( $# < 2 ? $# : 2 ))
    list=${*:-$(targets)}
    build || exit 1
    # FUZZ_JOBS processes (default a quarter of the CPUs: by day, other
    # sessions' timed boots share the machine; at night, more).
    jobs=${FUZZ_JOBS:-$(( $(nproc) > 4 ? $(nproc) / 4 : 1 ))}
    failed=
    for target in $list; do
        corpus=$OUT/corpus/$target
        crashes=$OUT/crashes/$target
        mkdir -p "$corpus" "$crashes"
        [ -n "$(ls "$corpus")" ] || seed "$target" "$corpus"
        log=$OUT/$target.log
        # -fork: each job a process of its own, so a crash or a leak in
        # one does not end the run, and the jobs share the corpus.
        # -timeout: an input that takes over 10 s is a hang - a loop a
        # parser must not have (libFuzzer's own limit is 20 minutes).
        "$BIN/$target" "$corpus" -fork="$jobs" -ignore_crashes=1 -ignore_timeouts=1 -timeout=10 -max_total_time="$seconds" \
            -artifact_prefix="$crashes/" -print_final_stats=1 > "$log" 2>&1
        found=$(ls "$crashes" | wc -l)
        edges=$(grep -o 'cov: [0-9]*' "$log" | tail -1)
        echo "fuzz: $target: ${seconds} s, ${edges:-cov: ?}, corpus $(ls "$corpus" | wc -l), crashes $found (log: $log)"
        if [ "$found" -gt 0 ]; then
            failed="$failed $target"
            # libFuzzer keeps every crashing input; one bug is often
            # thousands. Each place a panic happened, once, with an input.
            for input in $(ls -S "$crashes" | tail -50); do
                place=$(timeout 20 "$BIN/$target" -timeout=10 "$crashes/$input" 2>&1 | grep -a -m1 -A1 "panicked at\|ALARM: working on the last Unit for" | tr '\n' ' ' |
                        sed -e "s|.*panicked at $ROOT/||" -e 's/.*ALARM: working on the last Unit for \([0-9]*\) seconds.*/a hang (over 10 s)/' -e 's/(.*) //' -e 's/the len is [0-9]* but the index is [0-9]*/out of range/')
                echo "$place|$input"
            done | sort -t'|' -k1,1 -u | while IFS='|' read -r place input; do
                echo "    $place (smallest: $crashes/$input)"
            done
        fi
    done
    if [ -n "$failed" ]; then
        echo "fuzz: FAILED:$failed - the inputs are in $OUT/crashes/"
        exit 1
    fi
    ;;
*)
    sed -n '2,13p' "$0" | sed 's/^# \{0,1\}//'
    exit 2
    ;;
esac
