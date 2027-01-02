#!/bin/sh
# fuzz.sh - the parsers of untrusted input fuzzed on the host (K189,
# journal entry 162): fuzz/src/bin/*.rs, one target each, built with
# LLVM's coverage hooks and LLVM's libFuzzer - no crate from outside.
#
#   tools/fuzz.sh build             builds every target
#   tools/fuzz.sh run [SECONDS] [TARGET...]
#                                   each target (default: all; named, only they are built) for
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

build() { # build [TARGET...]: those only (mdns-1: another target's
    # break need not stop a run of these), or every target
    lib=$(library) || exit 1
    bins=--bins
    [ $# -gt 0 ] && bins=$(printf -- ' --bin %s' "$@")
    # sancov: a counter on every branch, the table of where they are, and
    # the comparisons' operands - what libFuzzer steers by (the flags
    # `cargo fuzz` gives). With --target, they reach the targets and the
    # parsers' crates, not build scripts.
    RUSTFLAGS="-C passes=sancov-module -C llvm-args=-sanitizer-coverage-level=4 \
-C llvm-args=-sanitizer-coverage-inline-8bit-counters -C llvm-args=-sanitizer-coverage-pc-table \
-C llvm-args=-sanitizer-coverage-trace-compares -C link-arg=$lib -C link-arg=-lstdc++ --cfg fuzzing" \
        cargo build --release --quiet --target $TRIPLE $bins
}

# A target's first inputs, when its corpus is empty: what the build
# already has - real programs, QEMU's own device tree, the TCP test's
# frames - so the fuzzer starts from valid input, not from nothing (an
# ELF file is refused below 64 bytes, and libFuzzer's first inputs are
# a few bytes long).
seed() { # seed TARGET DIR
    case $1 in
    elf)
        # (And the kernel's test programs for s390x, MIPS64 and SPARC64,
        # big-endian and MIPS's REL among them: K172.)
        for f in "$ROOT"/user/target/*-none*/release/* "$ROOT"/build/c/* "$ROOT"/kernel/kernel64/src/testdata/hello-*; do
            [ -f "$f" ] && [ ! -x "$f.d" ] && [ "$(head -c 4 "$f" | od -An -tx1 | tr -d ' ')" = 7f454c46 ] &&
                [ "$(stat -c %s "$f")" -lt 65536 ] && cp "$f" "$2/$(basename "$(dirname "$(dirname "$f")")")-$(basename "$f")"
        done 2>/dev/null
        ;;
    intl)
        # The catalogues the build compiles (K307, i18n-1: German and the
        # pseudo-locale), so the fuzzer starts from whole .mo files.
        for mo in "$ROOT"/build/locale/*/LC_MESSAGES/taaj.mo; do
            [ -f "$mo" ] && cp "$mo" "$2/$(basename "$(dirname "$(dirname "$mo")")").mo"
        done
        ;;
    png | jpeg)
        # The image crate's own test pictures (K122): every PNG colour
        # type and interlacing, JPEG baseline and progressive.
        ext=$1; [ "$ext" = jpeg ] && ext=jpg
        cp "$ROOT"/image/testdata/*."$ext" "$2"/ 2>/dev/null
        ;;
    pdf)
        # pdf-1's own test PDFs (tools/make-test-pdf.py): a table and a
        # stream cross-reference, an object stream, Flate, a picture,
        # text, a broken file and deep nesting (not the inflation bomb:
        # each run of it takes a second).
        python3 -I "$ROOT/tools/make-test-pdf.py" "$2" && rm -f "$2/bomb.pdf"
        ;;
    pdf_parts)
        # A CMap (1), a Flate stream for the filters (2), an answer and a
        # text record (3).
        printf '\001begincodespacerange <00> <FF> endcodespacerange 1 beginbfchar <41> <0041> endbfchar 1 begincidrange <20> <7E> 1 endcidrange' > "$2/seed-cmap"
        printf '\002\170\001\001\005\000\372\377hello\006\054\002\025' > "$2/seed-flate"
        printf '\003PDF1\003\000\000\000\001\000\000\000\000\000\000\000\000\000\000\000\000\000\031D\000\000\106D\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0\0A\0\0\0\1\0\2\0\3\0\4\0' > "$2/seed-answer"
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
    terminal)
        # What programs write to a terminal (k270-scrollback-1): the
        # first byte a grid's size, then steps of (kind | length << 3,
        # bytes) - colours of every kind, the cursor moved, regions, the
        # alternate screen, wide and combining characters, OSC strings, a
        # resize between, a search - for the fuzzer to start from.
        python3 -I - "$2" <<'TERM' 2>/dev/null
import sys
def steps(*parts):
    out = bytearray([0x93])
    for kind, data in parts:
        while data:
            piece, data = data[:31], data[31:]
            out += bytes([kind | len(piece) << 3]) + piece
    return bytes(out)
w = lambda s: (0, s.encode())
open(sys.argv[1] + "/colours", "wb").write(steps(w("\x1b[31mred\x1b[0m \x1b[38;5;208mo\x1b[48;2;1;2;3mrgb\x1b[1;3;4;7mstyle\x1b[m\r\n" * 6), (4, bytes([20, 5])), w("x" * 90), (5, b"red")))
open(sys.argv[1] + "/screen", "wb").write(steps(w("\x1b[2J\x1b[H\x1b[3;10r\x1b[5;5Hab\x1b[2K\x1b[?1049h\x1b[10;1Hfull\x1b7\x1b[?6h\x1b[2;2H\x1b8\x1b[?1049l\x1b[6n\x1b[c\x1b[3 q"), (6, b"")))
open(sys.argv[1] + "/text", "wb").write(steps(w("e\u0301 \u4e2d\u6587 \u0928\u092e\u0938\u094d\u0924\u0947 \x1b]0;title\x07\x1b]8;;http://x/\x1b\\link\x1b]8;;\x1b\\ \x1b]7;file:///tmp\x07\t\x1bH\x1b[g\r\n" * 4), (4, bytes([7, 3])), (4, bytes([200, 60])), (7, bytes([1, 2, 3, 4, 5]))))
TERM
        ;;
    avi)
        # Films the video player's test makes (video-1): with sound and
        # an index, and without either - small, so the fuzzer is quick.
        python3 -I "$ROOT/tools/make-test-avi.py" "$2/sound.avi" --width 16 --height 16 --fps 10 --seconds 0.3 > /dev/null
        python3 -I "$ROOT/tools/make-test-avi.py" "$2/silent.avi" --width 24 --height 8 --fps 25 --seconds 0.2 --no-sound --no-index > /dev/null
        ;;
    aac)
        # The HE-AAC test files (m8-small-1): SBR in single and pair
        # elements, coupled, and PS - so the fuzzer starts inside SBR.
        cp "$ROOT"/aac/testdata/he/*.aac "$2"/ 2>/dev/null
        ;;
    tpm_crb)
        # QEMU's tpm-crb page as SeaBIOS left it (tpm-crb-1), idle and
        # ready, then a 20-byte response for the buffer at 0x80.
        python3 -I -c '
import sys
page = bytes.fromhex("83000000000000000000000001000000000000000000000000000000000000000000000000000000000000000000000011580200141000000000000000000000000000000000000000000000000000000000000000000000800f00008000d4fe00000000800f00008000d4fe0000000000000000000000000000000000000000")
open(sys.argv[1] + "/qemu", "wb").write(page + bytes([0x80, 1, 0, 0, 0, 20]) + bytes(14))' "$2"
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
    vcard)
        # A card of each version the vcard crate reads (contacts-1): 4.0
        # with a group and parameters, 3.0 folded with TYPE=pref and a
        # base64 photo, 2.1 with QUOTED-PRINTABLE and a nested AGENT.
        printf 'BEGIN:VCARD\r\nVERSION:4.0\r\nUID:urn:uuid:1\r\nFN:Ada Lovelace\r\nN:Lovelace;Ada;;;\r\nORG:Engines;Research\r\nTEL;TYPE=cell;PREF=1:+44 20 7946 0001\r\nitem1.EMAIL;TYPE=work:ada@example.org\r\nitem1.X-ABLabel:x\r\nADR:;;1 Main St;London;;N1;UK\r\nBDAY:--1210\r\nNOTE:a\\, b\\nc\r\nX-Q;L="^n^'"'"'":v\r\nEND:VCARD\r\n' > "$2/v4.vcf"
        printf 'BEGIN:VCARD\nVERSION:3.0\nN:Hopper;Grace;;;\nFN:Grace\n Hopper\nEMAIL;TYPE=INTERNET,pref:g@example.mil\nBDAY:1906-12-09\nPHOTO;ENCODING=b;TYPE=JPEG:AAAA\nEND:VCARD\n' > "$2/v3.vcf"
        printf 'BEGIN:VCARD\r\nVERSION:2.1\r\nFN;CHARSET=UTF-8;ENCODING=QUOTED-PRINTABLE:Zo=C3=AB M=C3=\r\n=BCller\r\nTEL;CELL;PREF:+49 30 1\r\nAGENT:\r\nBEGIN:VCARD\r\nFN:x\r\nEND:VCARD\r\nEND:VCARD\r\n' > "$2/v21.vcf"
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
    aml_pci)
        # k13-pci-1: QEMU's q35 DSDT (its links on the LPC bridge's PIRQ
        # registers) and a PIIX-shaped one, and the fake-ssdt tables.
        cp "$ROOT/aml/testdata/q35-dsdt.aml" "$2/q35-dsdt"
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
    wireguard)
        # wireguard-1: a wg-quick file as a provider gives one (keys of
        # 32 bytes of 1 and 2 - no one's), and a datagram of each type.
        python3 -I -c '
import base64, sys
key = lambda b: base64.b64encode(bytes([b]) * 32).decode()
conf = f"[Interface]\nPrivateKey = {key(1)}\nAddress = 10.99.0.2/24, fd00::2/64\nDNS = 10.99.0.1\n\n[Peer]\nPublicKey = {key(2)}\nAllowedIPs = 0.0.0.0/0, ::/0\nEndpoint = vpn.example.org:51820\nPersistentKeepalive = 25\n"
open(sys.argv[1] + "/conf", "wb").write(bytes([0]) + conf.encode())
pieces = b"".join(bytes([n]) + bytes([kind]) + bytes(n - 1) for kind, n in ((1, 148), (2, 92), (3, 64), (4, 32)))
open(sys.argv[1] + "/datagrams", "wb").write(bytes([1]) + pieces)' "$2"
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
    bt_att)
        # bt-att-1: whole discoveries of the keyboard, every PDU answered
        # (0): with report IDs, a key typed (3: input report 1's handle,
        # 13) and the LEDs written (7); on a link not yet secure, made
        # authenticated half way (4); the boot keyboard only, the MTU 247.
        python3 -I -c '
import sys
answer = bytes([0]) * 300
key = bytes([3, 13, 8, 0, 0, 4, 0, 0, 0, 0, 0])
leds = bytes([7, 1, 1, 2]) + bytes([0]) * 4
open(sys.argv[1] + "/keyboard", "wb").write(bytes([1 | 2 | 4]) + answer + key + leds)
open(sys.argv[1] + "/pairing", "wb").write(bytes([2 | 4]) + answer + bytes([4, 2]) + answer + key)
open(sys.argv[1] + "/boot", "wb").write(bytes([1 | 2 << 3]) + answer + bytes([3, 18, 8, 0, 0, 5, 0, 0, 0, 0, 0]))' "$2"
        ;;
    bt_smp)
        # bt-smp-1: whole pairings, the host the initiator with a display
        # (yes/no) and MITM asked: with a keyboard (Passkey Entry, its
        # user typing what is shown) and with a display (Numeric
        # Comparison) - PDUs passed both ways (7, 0), the users answering
        # (3), the link encrypted (4).
        python3 -I -c '
import sys
both = bytes([7, 0]) * 8
run = both * 3 + bytes([3, 0]) + both * 12 + bytes([3, 0]) + both * 8 + bytes([4]) + both * 2
open(sys.argv[1] + "/passkey", "wb").write(bytes([0x80 | 2 << 4 | 1 << 1]) + run)
open(sys.argv[1] + "/compare", "wb").write(bytes([0x80 | 4 << 4 | 1 << 1]) + run)
open(sys.argv[1] + "/responder", "wb").write(bytes([0x81 | 1 << 4 | 2 << 1]) + bytes([0]) + run)' "$2"
        ;;
    bt_classic)
        # bt-classic-1: pairing device 0 by a passkey shown here (link key
        # request refused, I/O capabilities, the passkey shown, a type 8
        # key, authenticated, AES-CCM, 16 bytes); then down, and back with
        # the bond.
        python3 -I -c '
import sys
pair = bytes([0x00, 0x01, 0, 0x05, 0, 0, 0x05, 1, 0, 0x05, 4, 4, 0x40, 0xE2, 1, 0, 0x05, 7, 17]) + bytes([0x4C] * 16) + bytes([8])
pair += bytes([0x05, 8, 3, 0, 0, 0, 0x04, 0, 0, 2, 0x0C, 0, 0, 16])
back = bytes([0x03, 0, 0x00, 0x01, 0, 0x05, 0, 0, 0x05, 8, 3, 0, 0, 0, 0x04, 0, 0, 2, 0x0C, 0, 0, 16])
open(sys.argv[1] + "/pair", "wb").write(pair)
open(sys.argv[1] + "/back", "wb").write(pair + back)
# bt-classic-again-1: down, then the device pages this host, is taken,
# asks for its key, encrypts (AES-CCM), 16 bytes: secured.
again = bytes([0x03, 0, 0x0D, 0, 1, 0x01, 1, 0x05, 0, 0, 0x04, 1, 0, 2, 0x0C, 1, 0, 16])
open(sys.argv[1] + "/again", "wb").write(pair + again)' "$2"
        ;;
    bt_hidp)
        # bt-classic-hid-1: a keyboard with a descriptor on an
        # authenticated link, its SDP answer in pieces of 32, every ask
        # answered (zeros), then two reports; the boot protocol (no
        # descriptor); Just Works; a virtual cable unplugged.
        python3 -I -c '
import sys
answered = bytes(16)
reports = bytes([6, 4, 6, 0])
open(sys.argv[1] + "/report", "wb").write(bytes([0x2 | 0x4 | 0x10]) + answered + reports)
open(sys.argv[1] + "/boot", "wb").write(bytes([0x2 | 0x10]) + answered + reports)
open(sys.argv[1] + "/justworks", "wb").write(bytes([0x1 | 0x4]) + answered)
open(sys.argv[1] + "/unplug", "wb").write(bytes([0x2 | 0x4 | 0x8]) + answered + bytes([6, 4, 0x41, 1, 0x15]) + reports)
# bt-classic-again-1: a keyboard back opens control, then interrupt,
# itself (its descriptor kept; then without one: the boot protocol).
own = bytes([0x03, 1, 0, 0x03, 2, 1])
open(sys.argv[1] + "/again", "wb").write(bytes([0x2 | 0x4 | 0x40]) + own + reports)
open(sys.argv[1] + "/again-boot", "wb").write(bytes([0x2 | 0x40]) + own + bytes([0]) + reports)' "$2"
        ;;
    bt_bonds)
        # bt-bond-1: tables as bonds.rs writes them - none; one Just
        # Works bond; three (Numeric Comparison with an IRK and a random
        # static identity, Passkey Entry with a public identity, Passkey
        # typed by both); and (bt-keyring-1, version 2) two classic bonds
        # beside one LE bond.
        python3 -I -c '
import sys
def entry(peer, kind, flags, method, bits, ltk, irk=bytes(16), identity=bytes(7)):
    return bytes(peer) + bytes([kind, flags, method, bits]) + bytes([ltk]) * 16 + irk + identity + bytes(7)
def table(*entries, classic=()):
    return b"TBB\x02" + bytes([len(entries), len(classic), 0, 0]) + b"".join(entries) + b"".join(classic)
def classic_entry(peer, authenticated, key):
    return bytes(peer) + bytes([authenticated, 0]) + bytes([key]) * 16
open(sys.argv[1] + "/empty", "wb").write(table())
one = entry([1, 2, 3, 4, 5, 0xC6], 1, 0x02, 0, 0, 0x11)
open(sys.argv[1] + "/one", "wb").write(table(one))
nc = entry([7, 7, 7, 7, 7, 0x47], 1, 0x0F, 1, 0, 0x22, bytes([0xA5]) * 16, bytes([9, 9, 9, 9, 9, 0xC9, 1]))
pk = entry([8, 8, 8, 8, 8, 8], 0, 0x0B, 2, 1, 0x33, identity=bytes([5, 5, 5, 5, 5, 5, 0]))
both = entry([6, 6, 6, 6, 6, 6], 0, 0x03, 2, 2, 0x44)
open(sys.argv[1] + "/three", "wb").write(table(nc, pk, both))
classic = (classic_entry([1, 1, 1, 1, 0x05, 0], 1, 0x4C), classic_entry([2, 2, 2, 2, 0x05, 0], 0, 0x5D))
open(sys.argv[1] + "/classic", "wb").write(table(one, classic=classic))' "$2"
        ;;
    bt_le)
        # bt-le-1: the user asks to pair with device 1 (0, its top bits
        # 01), its link up as central (1), a bond from before for device
        # 2 and its link encrypted; a connection that failed; time.
        python3 -I -c '
import sys
pair = bytes([0x40, 0x41, 0x04 | 1])
bond = bytes([0x8B, 1, 0x80, 0x81, 0x04 | 2, 0x04, 0x04 | 2])
fail = bytes([0xC0, 0x02, 0x3E, 0x09, 40])
open(sys.argv[1] + "/pair", "wb").write(pair + bytes([0x05, 1, 7, 2, 2, 0, 0x0D, 16, 0, 2]))
open(sys.argv[1] + "/bond", "wb").write(bond)
open(sys.argv[1] + "/fail", "wb").write(fail)
# bt-hogp-1: a bond for device 2, watched for; it advertises, is
# connected to and encrypted; goes; advertises at once, then after 6 s.
back = bytes([0x8B, 1, 0x0C, 1, 0x8E, 1, 0x81, 0x04 | 2, 0x04, 0x04 | 2, 0x03, 2, 0x8E, 1, 0x09, 6, 0x8E, 1, 0x0D, 1, 0x0D, 0])
open(sys.argv[1] + "/back", "wb").write(back)' "$2"
        ;;
    hid_report)
        # bt-hogp-1: the HID specification's boot keyboard (63 bytes, and
        # a Usage Page of no bytes to make 64: four sixteens), then two
        # reports - Shift and A, then rollover.
        python3 -I -c '
import sys
d = bytes([0x05, 0x01, 0x09, 0x06, 0xA1, 0x01, 0x05, 0x07, 0x19, 0xE0, 0x29, 0xE7, 0x15, 0x00, 0x25, 0x01, 0x75, 0x01, 0x95, 0x08,
    0x81, 0x02, 0x95, 0x01, 0x75, 0x08, 0x81, 0x01, 0x95, 0x05, 0x75, 0x01, 0x05, 0x08, 0x19, 0x01, 0x29, 0x05, 0x91, 0x02, 0x95,
    0x01, 0x75, 0x03, 0x91, 0x01, 0x95, 0x06, 0x75, 0x08, 0x15, 0x00, 0x25, 0x65, 0x05, 0x07, 0x19, 0x00, 0x29, 0x65, 0x81, 0x00,
    0xC0, 0x04])
assert len(d) == 64
reports = bytes([8, 0x02, 0, 0x04, 0, 0, 0, 0, 0, 8, 0, 0, 1, 1, 1, 1, 1, 1])
open(sys.argv[1] + "/keyboard", "wb").write(bytes([4]) + d + reports)' "$2"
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
    sf2)
        # audio-k239-k242-1: the midi crate's generated test bank (its
        # tests keep midi/testdata/test.sf2 equal to it).
        cp "$ROOT/midi/testdata/test.sf2" "$2/test.sf2"
        ;;
    net_tcp)
        # net-tcp-fuzz-1: whole conversations, in the target's own steps
        # (fuzz/src/bin/net_tcp.rs): accepted, data both ways, a segment
        # past a gap then the gap filled, the peer's FIN and a close;
        # connected with K35's options, data, a clock jump of 5 s (a
        # retransmission) and a SACK; a connection reset.
        python3 -I -c 'import sys
d=sys.argv[1]
seg=lambda flags,seq,ack,n,opt=b"\x00": bytes([0,flags])+seq.to_bytes(2,"big",signed=True)+ack.to_bytes(2,"big",signed=True)+b"\xff\xff"+bytes([n])+opt
ack=0x10
accept=bytes([1])+seg(ack,0,0,25)+bytes([2,4,1,10])+seg(ack,0,0,0)+seg(ack,200,0,10)+seg(ack,0,0,50)+bytes([2,20])+seg(ack|1,0,0,0)+bytes([5,4,0x10,0])
open(d+"/accept","wb").write(accept)
synack=seg(0x12,0,0,0,bytes([7,0x05,0xb4,7]))
connect=bytes([2])+synack+seg(ack,0,0,25)+bytes([2,4,1,40,4,0x13,0x88])+seg(ack,-640,-320,0,bytes([0x10])+(-160).to_bytes(2,"big",signed=True)+(160).to_bytes(2,"big"))
open(d+"/connect","wb").write(connect)
open(d+"/reset","wb").write(bytes([1|4<<2])+seg(ack,0,0,8)+seg(0x04,0,0,0)+bytes([2,1,5]))' "$2"
        ;;
    net_apps)
        # A reader's byte, then its payload: a DNS answer (id written by
        # the target) for example.com, A 93.184.216.34 by a pointer to
        # the question; a DHCP offer (xid and address written by the
        # target) with options 53, 54, 1, 3, 6, 42, 51, 58, 59, and the
        # same as an ACK (dhcp-renew-1: the client's states); an NTP answer of
        # stratum 2; a hosts file.
        python3 -I -c 'import sys,struct
d=sys.argv[1]
q=b"\x07example\x03com\x00"+struct.pack(">HH",1,1)
dns=struct.pack(">HHHHHH",0,0x8180,1,1,0,0)+q+b"\xc0\x0c"+struct.pack(">HHIH",1,1,300,4)+bytes([93,184,216,34])
off=bytearray(240); off[0]=2; off[1]=1; off[2]=6; off[16:20]=bytes([10,0,2,15]); off[236:240]=bytes([99,130,83,99])
opts=bytes([53,1,2,54,4,10,0,2,2,1,4,255,255,255,0,3,4,10,0,2,2,6,4,10,0,2,3,42,4,10,0,2,2,51,4,0,0,14,16,58,4,0,0,7,8,59,4,0,0,12,78,255])
ntp=bytes([0x24,2,6,0xEC])+bytes(8)+b"GPS\x00"+struct.pack(">QQQQ",0xEB0000000,0xEB0000001,0xEB0000002,0xEB0000003)
open(d+"/dns","wb").write(b"\x00"+dns)
open(d+"/dhcp","wb").write(b"\x01"+bytes(off)+opts)
open(d+"/dhcpack","wb").write(b"\x01"+bytes(off)+bytes([53,1,5])+opts[3:])
open(d+"/ntp","wb").write(b"\x02"+ntp)
open(d+"/hosts","wb").write(b"\x03127.0.0.1 localhost loop\n::1 localhost\n# c\n10.0.2.2 gw example\n")' "$2"
        ;;
    http)
        printf 'GET /index.html HTTP/1.1\r\nHost: 10.0.2.15\r\nContent-Length: 0\r\n\r\n' > "$2/get"
        ;;
    mdns)
        # mdns-1: a query (QU, _ipp._tcp PTR, a known answer) and an
        # answer (PTR, SRV, TXT, A, AAAA, NSEC, compressed), each after
        # the byte that chooses source and time.
        printf '\000\000\000\000\000\000\001\000\001\000\000\000\000\004_ipp\004_tcp\005local\000\000\014\200\001\300\014\000\014\000\001\000\000\021\224\000\012\007Printer\300\014' > "$2/query"
        printf '\001\000\000\204\000\000\000\000\005\000\000\000\000\004_ipp\004_tcp\005local\000\000\014\000\001\000\000\021\224\000\011\006Office\300\014\300\047\000\041\200\001\000\000\000\170\000\015\000\000\000\000\002\167\004linux\300\026\300\047\000\020\200\001\000\000\021\224\000\015\014rp=ipp/print\300\076\000\001\200\001\000\000\000\170\000\004\012\000\002\002\300\076\000\057\200\001\000\000\000\170\000\010\300\076\000\004\100\000\000\010' > "$2/answer"
        ;;
    ipp)
        # mdns-1: RFC 8010's A.1 (Print-Job) and a Get-Printer-Attributes
        # answer with a collection, a range and a resolution, and a PWG
        # Raster page of two run-length lines.
        printf '\002\000\000\002\000\000\000\001\001\107\000\022attributes-charset\000\005utf-8\110\000\033attributes-natural-language\000\005en-us\105\000\013printer-uri\000\034ipp://printer.example.com/ipp\102\000\010job-name\000\006foobar\042\000\014ipp-attribute-fidelity\000\001\001\002\041\000\006copies\000\004\000\000\000\024\003%%PDF-1.4' > "$2/print-job"
        printf '\002\000\000\000\000\000\000\001\001\107\000\022attributes-charset\000\005utf-8\004\043\000\015printer-state\000\004\000\000\000\003\062\000\044pwg-raster-document-resolution-supported\000\011\000\000\001\054\000\000\001\054\003\063\000\013copies-supported\000\010\000\000\000\001\000\000\000\143\064\000\015media-col-default\000\000\112\000\000\000\012media-size\064\000\000\000\000\112\000\000\000\013x-dimension\041\000\000\000\004\000\000\122\010\067\000\000\000\000\067\000\000\000\000\003' > "$2/attributes"
        python3 -I -c '
import struct, sys
h = bytearray(1796)
h[0:9] = b"PwgRaster"
for at, v in ((276, 300), (280, 300), (372, 8), (376, 2), (384, 8), (388, 8), (392, 8), (400, 18), (420, 1), (452, 1)):
    h[at:at + 4] = struct.pack(">I", v)
open(sys.argv[1] + "/raster", "wb").write(b"RaS2" + bytes(h) + bytes([1, 3, 0x40, 0xFD, 1, 2, 3, 4]))' "$2"
        ;;
    usb_audio)
        # k240-uac2-1: QEMU's usb-audio (UAC1) with a 10.14 feedback
        # value after it, and a UAC2 DAC (a clock 0x29, two settings,
        # feedback) with its clock's RANGE answer - the configuration
        # padded to a multiple of 4, its length/4 the first byte. And
        # (usb-mic-1) a CM108 microphone.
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
seed("uac2-feedback", total(d), struct.pack("<I", 6 << 16), True)
# usb-mic-1: a CM108 microphone (lsusb: mono 16-bit at 48/44.1 kHz on
# isochronous IN 0x82, 100 bytes; a HID interface beside it).
m = [9, 2, 0, 0, 3, 1, 0, 0x80, 50, 9, 4, 0, 0, 0, 1, 1, 0, 0, 9, 0x24, 1, 0, 1, 55, 0, 1, 1,
     12, 0x24, 2, 2, 1, 2, 0, 1, 1, 0, 0, 0, 9, 0x24, 3, 7, 1, 1, 0, 8, 0, 7, 0x24, 5, 8, 1, 10, 0,
     9, 0x24, 6, 10, 2, 1, 0x43, 0, 0, 9, 4, 1, 0, 0, 1, 2, 0, 0, 9, 4, 1, 1, 1, 1, 2, 0, 0,
     7, 0x24, 1, 7, 1, 1, 0, 14, 0x24, 2, 1, 1, 2, 16, 2, 0x80, 0xBB, 0, 0x44, 0xAC, 0,
     9, 5, 0x82, 9, 100, 0, 1, 0, 0, 7, 0x25, 1, 1, 0, 0, 0,
     9, 4, 2, 0, 1, 3, 0, 0, 0, 9, 0x21, 0, 1, 0, 1, 0x22, 50, 0, 7, 5, 0x87, 3, 4, 0, 32]
seed("cm108-mic", total(m), b"", False)' "$2"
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
    audio_cards)
        # k240-switch-1: a CARDS answer as the mixer writes it (usbaudio
        # chosen, follow on; hda there, usbaudio there and playing,
        # bluetooth.audio not there), one with nothing chosen and no
        # card, and two audio.output values.
        python3 -I -c '
import sys
def card(flags, name): return bytes([flags, len(name)]) + name
answer = bytes([1, 8]) + b"usbaudio" + card(1, b"hda") + card(7, b"usbaudio") + card(4, b"bluetooth.audio")
open(sys.argv[1] + "/three", "wb").write(answer)
open(sys.argv[1] + "/none", "wb").write(bytes([0, 0]))
open(sys.argv[1] + "/kept", "wb").write(b"usbaudio follow")
open(sys.argv[1] + "/auto", "wb").write(b"auto")' "$2"
        ;;
    fat)
        # The first byte picks the volume (FAT12, FAT16, FAT32, exFAT); no
        # edits yet: each made volume mounted, walked and written as is.
        for k in 0 1 2 3; do printf "\\$(printf %o $k)" > "$2/kind-$k"; done
        ;;
    ttf)
        # fuzz-more-1: the small fonts the build carries - Latin with
        # kerning, and Indic and Thai shaping tables; the big ones (CJK)
        # would make every input as slow.
        for f in DejaVuSans NotoSansGurmukhi-Regular NotoSansThai-Regular NotoSansTamil-Regular NotoSansDevanagari-Regular; do
            cp "$ROOT"/fonts/$f.ttf "$ROOT"/fonts/disk/$f.ttf "$2"/ 2>/dev/null
        done
        ;;
    wifi_eap)
        # k218-eap-1: a whole EAP-TLS exchange, each frame passed as it is
        # (0 to the peer, 4 to the server), and one with a byte changed
        # half way; the peer's EAPOL-Start first.
        python3 -I -c '
import sys
whole = bytes([7]) + bytes([0, 4]) * 40
open(sys.argv[1] + "/whole", "wb").write(whole)
open(sys.argv[1] + "/changed", "wb").write(bytes([0, 4]) * 4 + bytes([1, 40, 2]) + bytes([0, 4]) * 30)' "$2"
        ;;
    wifi_auth)
        # k218-auth-1: a whole exchange for each method (first byte 0, 1,
        # 2: PEAP, TTLS-PAP, TTLS-MSCHAPv2), as wifi_eap's, and one long
        # enough for the reauthentication after it; and the
        # parsers (first byte 0x80) given an FTE with every subelement.
        python3 -I -c '
import sys
d = sys.argv[1]
for m in range(3):
    open(d + "/whole%d" % m, "wb").write(bytes([m, 7]) + bytes([0, 4]) * 60)
    open(d + "/again%d" % m, "wb").write(bytes([m, 7]) + bytes([0, 4]) * 140)
    open(d + "/changed%d" % m, "wb").write(bytes([m]) + bytes([0, 4]) * 8 + bytes([1, 60, 2]) + bytes([0, 4]) * 40)
fte = bytes([0, 3]) + bytes(16) + bytes(range(32)) + bytes(range(32, 64)) + bytes([1, 6]) + bytes(6) + bytes([3, 4]) + b"r0kh"
open(d + "/fte", "wb").write(bytes([0x80]) + fte)
open(d + "/avps", "wb").write(bytes([0x80, 0, 0, 0, 26, 0xc0, 0, 0, 13, 0, 0, 1, 0x37, 1]) + bytes(3))' "$2"
        ;;
    tls)
        # fuzz-more-1: a first byte to choose (fuzz/src/bin/tls.rs), then
        # a ServerHello and a HelloRetryRequest for its client (0); a
        # ClientHello for its server (1); the server's flight in the
        # clear for it to seal (2); what comes after a handshake (3); the
        # test chains and key files (4); extensions (5).
        python3 -I - "$ROOT/tls/tests/certs" "$2" <<'TLS' 2>/dev/null
import struct, sys
certs, out = sys.argv[1], sys.argv[2]
der = lambda name: open(f"{certs}/{name}", "rb").read()
v8 = lambda b: bytes([len(b)]) + b
v16 = lambda b: struct.pack(">H", len(b)) + b
v24 = lambda b: struct.pack(">I", len(b))[1:] + b
ext = lambda kind, data: struct.pack(">H", kind) + v16(data)
msg = lambda kind, body: bytes([kind]) + v24(body)
rec = lambda kind, body: bytes([kind, 3, 3]) + v16(body)
pieces = lambda items: b"".join(bytes([len(p)]) + p for p in items)
def write(name, data):
    open(f"{out}/{name}", "wb").write(data)
session = bytes((n * 37 + 11) & 0xFF for n in range(32, 64))
share = bytes(range(1, 33))
hello = msg(2, struct.pack(">H", 0x0303) + bytes([0x42]) * 32 + v8(session) + struct.pack(">HB", 0x1301, 0)
            + v16(ext(43, b"\x03\x04") + ext(51, struct.pack(">H", 0x1D) + v16(share))))
write("server-hello", bytes([0]) + pieces([rec(22, hello)]))
retry_random = bytes.fromhex("cf21ad74e59a6111be1d8c021e65b891c2a211167abb8c5e079e09e2c8a8339c")
retry = msg(2, struct.pack(">H", 0x0303) + retry_random + v8(session) + struct.pack(">HB", 0x1301, 0)
            + v16(ext(43, b"\x03\x04") + ext(51, struct.pack(">H", 0x17))))
write("hello-retry", bytes([0]) + pieces([rec(22, retry), rec(21, b"\x02\x28")]))
client_ext = (ext(0, v16(b"\x00" + v16(b"taaj.test"))) + ext(10, v16(struct.pack(">HH", 0x1D, 0x17)))
              + ext(13, v16(struct.pack(">HHH", 0x0807, 0x0403, 0x0804))) + ext(43, v8(b"\x03\x04"))
              + ext(51, v16(struct.pack(">H", 0x1D) + v16(share))))
client_hello = msg(1, struct.pack(">H", 0x0303) + bytes(32) + v8(bytes(32)) + v16(struct.pack(">HH", 0x1301, 0x1303)) + v8(b"\x00") + v16(client_ext))
record = rec(22, client_hello)
write("client-hello", bytes([1]) + pieces([record[i:i + 200] for i in range(0, len(record), 200)]))
chain = msg(11, v8(b"") + v24(b"".join(v24(der(n)) + v16(b"") for n in ("leaf.der", "intermediate.der"))))
flight = msg(8, v16(b"")) + chain + msg(15, struct.pack(">H", 0x0807) + v16(bytes(64))) + msg(20, bytes(32))
write("flight", bytes([2]) + pieces([bytes([22]) + flight[i:i + 250] for i in range(0, len(flight), 250)]))
write("request", bytes([2]) + pieces([bytes([22]) + msg(8, v16(b"")) + msg(13, v8(b"") + v16(ext(13, v16(b"\x08\x07"))))]))
after = [bytes([22]) + msg(4, bytes(8) + v8(b"n") + v16(b"ticket") + v16(b"")), bytes([22]) + msg(24, b"\x01"), bytes([23]) + b"hello", bytes([21, 1, 0])]
write("connected", bytes([3]) + pieces(after))
for name in ("leaf.der", "rsa-leaf.der", "ec-leaf.pk8.der", "ec-leaf.sec1.der", "leaf.pk8.der"):
    write("one-" + name, bytes([4]) + der(name))
for leaf, middle in (("leaf", "intermediate"), ("ec-leaf", "ec-intermediate"), ("rsa-leaf", "rsa-intermediate")):
    write("chain-" + leaf, bytes([4]) + b"".join(v16(der(n + ".der")) for n in (leaf, middle)))
write("extensions", bytes([5]) + v16(client_ext))
TLS
        ;;
    pkg)
        # fuzz-more-1: a first byte to choose (fuzz/src/bin/pkg.rs), then
        # a package, an index and lists before the harness signs them;
        # signature blocks naming the harness's fixed keys; the texts.
        python3 -I - "$2" <<'PKG' 2>/dev/null
import hashlib, struct, sys
out = sys.argv[1]
def write(name, data):
    open(f"{out}/{name}", "wb").write(data)
files = [(1, 0o755, b"bin/hello", b"\x7fELF hello"), (2, 0o755, b"share/hello", b""), (1, 0o644, b"share/hello/README", b"Hello.\n"), (3, 0o777, b"bin/hi", b"hello")]
header = b"package hello\nversion 1.2.3\nsummary Says hello\nneeds libc 1.0.0\nneeds term\n"
manifest = b"uses files\n"
body = b"TAAJPKG1" + struct.pack("<I", len(header)) + header + struct.pack("<I", len(manifest)) + manifest + struct.pack("<I", len(files))
for kind, mode, path, data in files:
    body += bytes([kind]) + struct.pack("<HH", mode, len(path)) + path + struct.pack("<Q", len(data)) + (bytes(32) if kind == 2 else hashlib.sha256(data).digest())
body += b"".join(data for _, _, _, data in files)
write("package", bytes([0]) + body)
digest = hashlib.sha256(body).hexdigest()
index = f"TheTaaJ repository 1\nrepository main\nsequence 7\nexpires 1900000000\npackage hello 1.2.3 {len(body)} {digest}\nneeds libc 1.0.0\nneeds term\npackage libc 1.0.0 10 {'0' * 64}\n"
write("index", bytes([1]) + index.encode())
write("programs", bytes([2]) + f"TheTaaJ programs 1\nprogram cat 100 {'a' * 64}\nprogram ls 200 {'b' * 64}\n".encode())
write("user-programs", bytes([2]) + f"TheTaaJ user programs 1 taaj\nprogram game 300 {'c' * 64} files=files.look,net\nprogram tool 4 {'d' * 64} -\n".encode())
hybrid_id = b"TheTaaJ hybrid key 1\0"
for name, version, algorithm, key_id in (("ed25519", 1, 1, hashlib.sha256(bytes([4] * 32)).digest()),
                                         ("hybrid", 2, 2, hashlib.sha256(hybrid_id + bytes([6] * 32) + bytes([7] * 1952)).digest())):
    tail = b"TSIG" + bytes([version, algorithm]) + key_id + bytes(range(64))
    write("block-" + name, bytes([3]) + body + (bytes(3309) if version == 2 else b"") + tail)
write("mldsa", bytes([4]) + bytes((n * 7) & 0xFF for n in range(3309)) + b"content")
for n, text in enumerate([header, b"hello 1.2.3\nlibc 1.0.0\n", b"when 1700000000\nrepository main\nsequence 7\nsource https://pkg.taaj.test/main\nsnapshot pkg-update-7-1700000000\n",
                          b"HTTP/1.1 200 OK\r\nContent-Length: 12\r\n\r\n", b"https://10.0.2.2:8443/repo", b"7 " + b"ab" * 32 + b"\n"]):
    write(f"text-{n}", bytes([5]) + text)
PKG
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
    # Only the targets named, when named.
    build "$@" || exit 1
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
