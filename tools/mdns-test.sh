#!/bin/bash
# mdns-test.sh ISO DISK LOG - Multicast DNS, DNS-SD and driverless
# printing against Linux's own (mdns-1, docs/design/mdns.md).
#
# TheTaaJ on a tap in a network namespace of this user's own (unshare
# -rnm: no root, nothing changed on the host), as tools/nettap does. In
# the namespace, on the tap (10.0.2.2/24):
#
#   - Avahi's avahi-daemon, as the host `linuxpeer`, with a dbus-daemon
#     of its own; it announces `LinuxSSH` (_ssh._tcp, port 22), and
#     claims `taaj.local` for 10.0.2.77 (avahi-publish-address), so that
#     TheTaaJ's own name meets a conflict and is renamed `taaj-2`;
#   - CUPS's ippeveprinter, `TestPrinter`, an IPP Everywhere printer
#     taking PDF, JPEG and PWG Raster on port 8631, registered through
#     that Avahi (_ipp._tcp and _ipps._tcp), each job's document kept;
#   - a sender of hostile packets (python, under a memory limit).
#
# On TheTaaJ, typed:
#
#   dns-sd -G v4 linuxpeer.local     Avahi's host found: 10.0.2.2
#   ping linuxpeer.local 2           the resolver's .local path
#   dns-sd -B _ssh._tcp              LinuxSSH browsed
#   dns-sd -L LinuxSSH _ssh._tcp     and looked up: port 22
#   print -l                         TestPrinter listed (ipps and ipp)
#   print -a -P URI -u               its attributes, over IPP/2.0
#   print -P TestPrinter -u -t mdnspdf /doc.pdf   PDF: its IPPS refused
#                                    (self-signed), plain IPP as -u allows
#   print -P URI -u -t mdnsjpeg /photo.jpg     JPEG as it is
#   print -P URI -u -t mdnspng /picture.png    PNG made PWG Raster
#   dns-sd -G v4 ghost.local         answered only with IP TTL 1: nothing
#   dns-sd -G v4 ghost2.local        answered with TTL 255: 10.0.2.77
#   (2000 hostile packets) then linuxpeer.local again, and dns-sd -S
#   setting set mdns.announce yes; dns-sd -R TaajWeb _http._tcp 8080 &
#
# and on this side, once TheTaaJ says its service is announced:
# avahi-resolve finds `taaj-2.local` at 10.0.2.15, and avahi-browse
# finds `TaajWeb` on taaj-2.local:8080.
#
# The printed documents are checked here byte for byte (PDF, JPEG), and
# the raster read: its header, and the picture's dark pixels on the page.
#
# AVAHI_ROOT: a directory with Ubuntu's avahi-daemon, avahi-utils,
# libavahi-*, libdaemon0 and cups-ipp-utils unpacked in it (dpkg-deb -x;
# nothing installed) - its usr/sbin/avahi-daemon, usr/bin/avahi-*,
# usr/sbin/ippeveprinter and usr/lib/x86_64-linux-gnu. Fails without
# it, naming the packages (docs/design/mdns.md: never a silent pass). Not
# in test64; run it under the boots' lock.
set -u
# No file this script was given open beyond 0-2 - above all not a boot
# lock's (boot2.sh's flock): a helper that outlived the test once held
# both boot slots for about an hour (journal NNN-mdns-1, bug 8). Bash,
# not dash: dash cannot close a descriptor above 9. (255 is bash's own,
# the script being read.)
for fd in /proc/$$/fd/*; do
    fd=${fd##*/}
    [ "$fd" -gt 2 ] 2>/dev/null && [ "$fd" -ne 255 ] && eval "exec $fd>&-" 2>/dev/null
done
ISO=$1
DISK=$2
LOG=$3
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
WORK=$LOG.d
URI=ipp://linuxpeer.local:8631/ipp/print

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

# Python only under a memory limit (the machine is shared).
py() {
    XDG_RUNTIME_DIR=${XDG_OUTER:-$XDG_RUNTIME_DIR} DBUS_SESSION_BUS_ADDRESS=unix:path=${XDG_OUTER:-$XDG_RUNTIME_DIR}/bus \
        systemd-run --user --scope -q -p MemoryMax=1G python3 -I "$@"
}

if [ -z "${MDNS_TEST_NS:-}" ]; then
    A=${AVAHI_ROOT:-}
    if [ -z "$A" ] || [ ! -x "$A/usr/sbin/avahi-daemon" ] || [ ! -x "$A/usr/sbin/ippeveprinter" ]; then
        fail "no Avahi and ippeveprinter: AVAHI_ROOT must name Ubuntu's avahi-daemon, avahi-utils, libavahi-core7, libavahi-common3, libavahi-client3, libdaemon0 and cups-ipp-utils unpacked (dpkg-deb -x)"
    fi
    command -v dbus-daemon > /dev/null || fail "no dbus-daemon (the dbus-daemon package)"
    # The last run's log goes too: the helpers below act on what the log
    # says (the ghost and flood steps, "announced: "), and read the old
    # one until qemu-boot.sh began the new - twice they acted at once,
    # before the machine had booted (journal NNN-mdns-1, bug 9).
    rm -rf "$WORK" "$LOG" && mkdir -p "$WORK/spool" "$WORK/home" "$WORK/xdg" || fail "no work directory"
    # The documents printed, put on the test disk.
    printf '%%PDF-1.4\n1 0 obj << /Type /Catalog >> endobj\n%% mdns-test %s\ntrailer << /Root 1 0 R >>\n%%%%EOF\n' "$(date +%s)" > "$WORK/doc.pdf"
    cp "$ROOT/image/testdata/base420.jpg" "$WORK/photo.jpg" || fail "no test JPEG"
    cp "$ROOT/image/testdata/grey4.png" "$WORK/picture.png" || fail "no test PNG"
    for f in doc.pdf photo.jpg picture.png; do
        "$TFSTOOL" put "$DISK" "$f" "$WORK/$f" > /dev/null || fail "cannot put $f on the disk"
    done
    # Avahi's settings, a bus of its own, and the users it looks up.
    cat > "$WORK/avahi.conf" <<EOF
[server]
host-name=linuxpeer
domain-name=local
use-ipv4=yes
use-ipv6=yes
allow-interfaces=taaj0
ratelimit-interval-usec=1000000
ratelimit-burst=1000
[publish]
publish-workstation=no
EOF
    cat > "$WORK/dbus.conf" <<EOF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-BUS Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>system</type>
  <listen>unix:path=/run/dbus/system_bus_socket</listen>
  <auth>EXTERNAL</auth>
  <policy context="default">
    <allow user="*"/> <allow own="*"/> <allow send_type="method_call"/>
    <allow send_destination="*"/> <allow receive_sender="*"/>
  </policy>
</busconfig>
EOF
    { cat /etc/passwd; echo 'avahi:x:0:0:avahi:/:/bin/false'; echo 'messagebus:x:0:0:bus:/:/bin/false'; } > "$WORK/passwd"
    { cat /etc/group; echo 'avahi:x:0:'; echo 'netdev:x:0:'; } > "$WORK/group"
    # What is typed (key-names.py is python: under the limit, here).
    keys() { py "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"; }
    step() { # step NAME COMMAND...: each marked "== NAME ==" in the log
        out="$(keys "echo == $1 ==") ret ~"
        shift
        for command in "$@"; do out="$out $(keys "$command") ret ~~"; done
        echo "$out"
    }
    KEYS="see:this,machine,is \
$(step resolve 'dns-sd -G v4 linuxpeer.local' 'ping linuxpeer.local 2') \
$(step browse 'dns-sd -B _ssh._tcp' 'dns-sd -L LinuxSSH _ssh._tcp') \
$(step printers 'print -l' "print -a -P $URI -u") \
$(step pdf "print -P TestPrinter -u -t mdnspdf /doc.pdf") \
$(step jpeg "print -P $URI -u -t mdnsjpeg /photo.jpg") \
$(step png "print -P $URI -u -t mdnspng /picture.png") \
$(step ghost 'dns-sd -G v4 ghost.local' 'dns-sd -G v4 ghost2.local') \
$(step flood 'dns-sd -B _flood._tcp -t 5' 'dns-sd -G v4 linuxpeer.local' 'dns-sd -S') \
$(step announce 'setting set mdns.announce yes' 'dns-sd -R TaajWeb _http._tcp 8080 path=/ &') \
see~~:announced: $(keys 'dns-sd -B _hostdone._tcp -t 5') ret ~~ $(keys 'dns-sd -B _hostdone._tcp -t 5') ret ~~ \
$(keys 'dns-sd -B _hostdone._tcp -t 5') ret ~~ $(keys 'echo == end ==') ret ~"
    export KEYS WORK AVAHI_ROOT
    export XDG_OUTER=$WORK/xdg REAL_XDG=$XDG_RUNTIME_DIR
    MDNS_TEST_NS=1 exec unshare -rnm "$0" "$@"
fi

# ----- in the namespace ---------------------------------------------------
A=$AVAHI_ROOT
L=$A/usr/lib/x86_64-linux-gnu
# This user's systemd, for py's limits: its runtime directory, before
# /run is covered.
mount --bind "$REAL_XDG" "$XDG_OUTER" || fail "cannot keep the runtime directory"
mount --bind "$WORK/passwd" /etc/passwd && mount --bind "$WORK/group" /etc/group || fail "cannot bind the users"
mount -t tmpfs tmpfs /run && mkdir -p /run/dbus /run/avahi-daemon || fail "no /run of its own"
ip link set lo up
ip tuntap add dev taaj0 mode tap || fail "no tap device in the namespace"
ip link set taaj0 multicast on
ip addr add 10.0.2.2/24 dev taaj0
ip link set taaj0 up
ip route add 224.0.0.0/4 dev taaj0

# Every helper is this script's child, never a daemon of its own (no
# --fork: bug 8), so that it can be stopped, and is stopped on every way
# out - the end, a failure, INT or TERM.
pids=
descendants() { # every process under $1, deepest first
    local child
    for child in $(pgrep -P "$1"); do
        descendants "$child"
        echo "$child"
    done
}
stop_helpers() {
    local all
    all=$(for pid in $pids; do descendants "$pid"; echo "$pid"; done)
    [ -n "$all" ] || return 0
    kill $all 2>/dev/null
    for _ in 1 2 3 4 5 6 7 8 9 10; do
        kill -0 $all 2>/dev/null || break
        sleep 0.5
    done
    kill -KILL $all 2>/dev/null
    wait 2>/dev/null
    pids=
}
trap stop_helpers EXIT
trap 'exit 1' INT TERM
dbus-daemon --config-file="$WORK/dbus.conf" --nofork --nopidfile > "$WORK/dbus.log" 2>&1 &
pids="$pids $!"
sleep 1
kill -0 $! 2>/dev/null || fail "no dbus-daemon: $(cat "$WORK/dbus.log")"
LD_LIBRARY_PATH=$L "$A/usr/sbin/avahi-daemon" --no-drop-root --no-chroot --no-rlimits -f "$WORK/avahi.conf" > "$WORK/avahi.log" 2>&1 &
pids="$pids $!"
sleep 2
LD_LIBRARY_PATH=$L "$A/usr/bin/avahi-publish" -s LinuxSSH _ssh._tcp 22 > "$WORK/publish-ssh.log" 2>&1 &
pids="$pids $!"
LD_LIBRARY_PATH=$L "$A/usr/bin/avahi-publish" -a -R taaj.local 10.0.2.77 > "$WORK/publish-taaj.log" 2>&1 &
pids="$pids $!"
HOME=$WORK/home LD_LIBRARY_PATH=$L "$A/usr/sbin/ippeveprinter" -k -d "$WORK/spool" -p 8631 \
    -f application/pdf,image/jpeg,image/pwg-raster TestPrinter > "$WORK/ippeveprinter.log" 2>&1 &
pids="$pids $!"

# The hostile side, as the machine reaches each step.
py - "$LOG" > "$WORK/hostile.log" 2>&1 <<'PY' &
import os, random, socket, struct, sys, time
log = sys.argv[1]
def wait(text, seconds=600):
    end = time.time() + seconds
    while time.time() < end:
        try:
            if text.encode() in open(log, "rb").read():
                return True
        except OSError:
            pass
        time.sleep(0.2)
    return False
def sender(ttl):
    s = socket.socket(socket.AF_INET, socket.SOCK_DGRAM)
    s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    s.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_TTL, ttl)
    s.setsockopt(socket.IPPROTO_IP, socket.IP_MULTICAST_IF, socket.inet_aton("10.0.2.2"))
    s.bind(("10.0.2.2", 5353))
    return s
def name(text):
    return b"".join(bytes([len(l)]) + l.encode() for l in text.split(".")) + b"\0"
def answer(host, address):
    return struct.pack(">HHHHHH", 0, 0x8400, 0, 1, 0, 0) + name(host) + struct.pack(">HHIH", 1, 0x8001, 120, 4) + socket.inet_aton(address)
low, high = sender(1), sender(255)
group = ("224.0.0.251", 5353)
if not wait("== ghost =="):
    sys.exit("no ghost step")
# ghost.local from a packet whose IP TTL is 1 (off the link, or not
# mDNS): never believed. ghost2.local at 255: believed. Sent until the
# next step starts (at most 2 minutes): mdnsd keeps only answers a
# question is open for, and on a loaded host the second question once
# started after a fixed 12 s of them had ended.
end = time.time() + 120
while time.time() < end and b"\n== flood ==" not in open(log, "rb").read().replace(b"\r", b""):
    low.sendto(answer("ghost.local", "10.0.2.66"), group)
    high.sendto(answer("ghost2.local", "10.0.2.77"), group)
    time.sleep(0.2)
print("ghost answers sent")
if not wait("== flood =="):
    sys.exit("no flood step")
random.seed(6762)
loop = struct.pack(">HHHHHH", 0, 0x8400, 0, 1, 0, 0) + b"\xc0\x0c" + struct.pack(">HHIH", 1, 1, 120, 4) + bytes(4)
deep = struct.pack(">HHHHHH", 0, 0x8400, 0, 1, 0, 0) + b"\x01a" * 130 + b"\0" + struct.pack(">HHIH", 1, 1, 120, 4) + bytes(4)
counts = struct.pack(">HHHHHH", 0, 0x8400, 0xFFFF, 0xFFFF, 0xFFFF, 0xFFFF)
for n in range(2000):
    kind = n % 5
    if kind == 0:
        data = loop
    elif kind == 1:
        data = deep
    elif kind == 2:
        data = counts + bytes(random.randrange(64))
    elif kind == 3:
        data = bytes(random.randrange(256) for _ in range(random.randrange(1, 1500)))
    else:
        data = answer("flood%d.local" % n, "10.0.2.%d" % (n % 250 + 1))
    high.sendto(data, group)
    if n % 100 == 0:
        time.sleep(0.05)
print("flood sent")
PY
pids="$pids $!"

# This side's checks of TheTaaJ's own name and service, once announced.
(
    waited=0
    until grep -aq 'announced: ' "$LOG" 2>/dev/null; do
        [ $waited -ge 1800 ] && exit 1
        sleep 0.5
        waited=$((waited + 1))
    done
    sleep 1
    LD_LIBRARY_PATH=$L timeout 10 "$A/usr/bin/avahi-resolve" -4 -n taaj-2.local > "$WORK/resolved.txt" 2>&1
    LD_LIBRARY_PATH=$L timeout 10 "$A/usr/bin/avahi-browse" -rpt _http._tcp > "$WORK/browsed.txt" 2>&1
    LD_LIBRARY_PATH=$L timeout 10 "$A/usr/bin/avahi-publish" -s HostDone _hostdone._tcp 9 > /dev/null 2>&1
) &
pids="$pids $!"

echo "Booting TheTaaJ on a tap beside Avahi and ippeveprinter (log: $LOG)..."
DISK="$DISK" SMP=2 QEMU_ARGS="-netdev tap,id=n0,ifname=taaj0,script=no,downscript=no -device virtio-net-pci,netdev=n0" \
    "$SCRIPTS/qemu-boot.sh" "$ISO" "$LOG" 420
stop_helpers
# None may outlive the test (bug 8): nothing left under this script, and
# no helper anywhere still started with this test's files.
# Live ones only: not this check's own subshell, not one ending as it is
# looked at (the first version failed on a process already gone), and
# still there two seconds later.
still() {
    local p
    for p in $(pgrep -P $$; pgrep -f -- "config-file=$WORK/dbus.conf|-f $WORK/avahi.conf|-d $WORK/spool"); do
        [ "$p" = "$BASHPID" ] && continue
        case $(ps -o stat= -p "$p" 2>/dev/null) in
        "" | Z*) ;;
        *) echo "$p" ;;
        esac
    done
}
left=$(still)
[ -z "$left" ] || { sleep 2; left=$(still); }
[ -z "$left" ] || fail "helpers outlived the test: $(ps -o pid=,args= -p "$(echo $left | tr ' ' ,)")"

# ----- the checks ----------------------------------------------------------
log() { tr -d '\r' < "$LOG"; }
between() { log | sed -n "/^== $1 ==/,/^== $2 ==/p"; }
# The echo's own output, not the shell's copy of the typed line.
log | grep -q '^== end ==$' || fail "the machine did not reach the end"
# From the first step on: the self-tests before it crash programs on
# purpose (peek, cli, port, memro, gs, echod).
log | sed -n '/^== resolve ==$/,$p' | grep -E 'panicked|killed:|crash report|KERNEL PANIC|CPU EXCEPTION|^\[init\] (net|mdnsd) ended with code' && fail "something crashed"
between resolve browse | grep -q '^linuxpeer.local  10.0.2.2$' || fail "dns-sd -G did not find linuxpeer.local at 10.0.2.2"
between resolve browse | grep -q '^linuxpeer.local is 10.0.2.2$' || fail "ping did not resolve linuxpeer.local"
between resolve browse | grep -q 'from 10.0.2.2: seq=' || fail "ping linuxpeer.local was not answered"
between browse printers | grep -q '^LinuxSSH  _ssh._tcp.local$' || fail "LinuxSSH was not browsed"
between browse printers | grep -q '^LinuxSSH can be reached at linuxpeer.local.*:22$' || fail "LinuxSSH was not looked up"
between printers pdf | grep -q '^TestPrinter  (ipps and ipp)' || fail "print -l did not list TestPrinter"
between printers pdf | grep -q 'printer-state: 3' || fail "print -a did not get the printer's attributes"
for pair in pdf:jpeg jpeg:png png:ghost; do
    between "${pair%:*}" "${pair#*:}" | grep -q '^job [0-9]*: completed$' || fail "the ${pair%:*} job did not complete"
done
between pdf jpeg | grep -q 'IPPS failed .*plain IPP, as -u allows' || fail "print -P TestPrinter -u did not say it fell back to plain IPP"
cmp -s "$WORK/doc.pdf" "$(ls "$WORK"/spool/*-mdnspdf.* 2>/dev/null | head -1)" || fail "the PDF printed is not the file's bytes"
cmp -s "$WORK/photo.jpg" "$(ls "$WORK"/spool/*-mdnsjpeg.* 2>/dev/null | head -1)" || fail "the JPEG printed is not the file's bytes"
raster=$(ls "$WORK"/spool/*-mdnspng.* 2>/dev/null | head -1)
[ -n "$raster" ] || fail "no raster was printed"
py - "$raster" > "$WORK/raster.txt" 2>&1 <<'PY' || fail "the raster printed is wrong: $(cat "$WORK/raster.txt")"
import struct, sys
data = open(sys.argv[1], "rb").read()
assert data[:4] == b"RaS2", "no sync word"
h = data[4:4 + 1796]
get = lambda at: struct.unpack(">I", h[at:at + 4])[0]
width, height, bpp, line = get(372), get(376), get(388), get(392)
assert h[:9] == b"PwgRaster", "no media class"
assert get(276) == get(280) and get(276) in (150, 300, 600), "resolution %d" % get(276)
assert width == get(352) * get(276) // 72 and height == get(356) * get(280) // 72, "size"
channels = bpp // 8
assert line == width * channels, "bytes per line"
at, y, dark, first = 4 + 1796, 0, 0, None
while y < height:
    repeat = data[at] + 1; at += 1
    out = bytearray()
    while len(out) < line:
        code = data[at]; at += 1
        if code < 128:
            out += data[at:at + channels] * (code + 1); at += channels
        else:
            n = (257 - code) * channels
            out += data[at:at + n]; at += n
    assert len(out) == line, "a line's runs"
    if any(b < 128 for b in out):
        dark += repeat
        first = y if first is None else first
    y += repeat
assert at == len(data), "bytes after the page"
assert dark > height // 2, "the picture does not fill the page's height: %d of %d lines" % (dark, height)
print("raster %dx%d at %d dpi, %d channel(s), picture on %d lines from %d" % (width, height, get(276), channels, dark, first))
PY
between ghost flood | grep -q '^ghost.local ' && fail "ghost.local was believed from a packet of IP TTL 1"
between ghost flood | grep -q '^ghost2.local  10.0.2.77$' || fail "ghost2.local (TTL 255) was not found"
between flood announce | grep -q '^linuxpeer.local  10.0.2.2$' || fail "linuxpeer.local was not found after the flood"
grep -q 'flood sent' "$WORK/hostile.log" || fail "the hostile packets were not sent: $(cat "$WORK/hostile.log")"
log | grep -q '^\[mdnsd\] this machine is taaj-2.local on the link$' || fail "mdnsd did not say it took taaj-2.local"
grep -q 'taaj-2.local.10.0.2.15' "$WORK/resolved.txt" || fail "Avahi did not resolve taaj-2.local: $(cat "$WORK/resolved.txt")"
grep -q '^=;taaj0;IPv4;TaajWeb;.*;taaj-2.local;10.0.2.15;8080;' "$WORK/browsed.txt" || fail "Avahi did not browse TaajWeb: $(cat "$WORK/browsed.txt")"
cat "$WORK/raster.txt"
between flood announce | tail -20
echo "mdns-test: Avahi resolved and browsed TheTaaJ, TheTaaJ resolved and browsed Linux, three jobs printed and checked"
exit 0
