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
        # target) with options 53, 54, 1, 3, 6, 42, 51; an NTP answer of
        # stratum 2; a hosts file.
        python3 -I -c 'import sys,struct
d=sys.argv[1]
q=b"\x07example\x03com\x00"+struct.pack(">HH",1,1)
dns=struct.pack(">HHHHHH",0,0x8180,1,1,0,0)+q+b"\xc0\x0c"+struct.pack(">HHIH",1,1,300,4)+bytes([93,184,216,34])
off=bytearray(240); off[0]=2; off[1]=1; off[2]=6; off[16:20]=bytes([10,0,2,15]); off[236:240]=bytes([99,130,83,99])
opts=bytes([53,1,2,54,4,10,0,2,2,1,4,255,255,255,0,3,4,10,0,2,2,6,4,10,0,2,3,42,4,10,0,2,2,51,4,0,0,14,16,255])
ntp=bytes([0x24,2,6,0xEC])+bytes(8)+b"GPS\x00"+struct.pack(">QQQQ",0xEB0000000,0xEB0000001,0xEB0000002,0xEB0000003)
open(d+"/dns","wb").write(b"\x00"+dns)
open(d+"/dhcp","wb").write(b"\x01"+bytes(off)+opts)
open(d+"/ntp","wb").write(b"\x02"+ntp)
open(d+"/hosts","wb").write(b"\x03127.0.0.1 localhost loop\n::1 localhost\n# c\n10.0.2.2 gw example\n")' "$2"
        ;;
    http)
        printf 'GET /index.html HTTP/1.1\r\nHost: 10.0.2.15\r\nContent-Length: 0\r\n\r\n' > "$2/get"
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
