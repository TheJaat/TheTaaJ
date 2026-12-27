#!/bin/sh
# loader-safe-test.sh - imaged and disks that go bad (loader-safe-1):
# imaged copies a program's file by MEMORY_READ with a deadline, never
# through a mapping, so neither a page its file service cannot read nor
# a disk that stopped answering reaches it as a fault or a wait without
# end. And a TaajFS USB stick that goes bad.
#
#   usage: loader-safe-test.sh IMAGE DISK LOG SCRIPTS TFSTOOL C_DIR IMAGEDASK
#
# IMAGE the PC's boot image; DISK the system disk (a test disk with the
# base libc package, TEST_LIBC_PACKAGE=yes); LOG where the logs go;
# SCRIPTS kernel64/scripts (qemu-boot.sh, key-names.py); TFSTOOL the host
# tool; C_DIR the C build directory (dynamic/chello: linked with libc.so);
# IMAGEDASK the imagedask program.
#
# The programs: the dynamic chello, made 6 MiB (one 32 MiB) by random
# bytes after it, and those bytes made a segment of it (a read-only
# PT_LOAD from 1 MiB on) - past one MAP (fileserver's PAGED_MIN), so its
# file service hands it out paged (a clean object), and imaged is handed
# an alias of it. In a "bad" one, a block 3 MiB in - in that segment -
# changed on the disk's image after it was written: its checksum no
# longer matches, its file service cannot read it and says so to the
# kernel (memory_lose, K294) - which ends whoever touches that page
# through a mapping, as imaged's link did before loader-safe-1. On the
# system disk: /dynchello (the program as it is), /bigok, /bigbad,
# /bigload and /bigslow. On a TaajFS stick (QEMU's usb-storage on xHCI,
# its drive "stick"): bad and slow. (mnt serves a stick's files as
# copies, never paged - its stores do not hold files, `Store::hold_file`
# - so a stick's program reaches imaged as a sealed copy the shell read.)
#
# One boot of the PC:
#
#   /bigbad                          refused by imaged - a page of it
#                                    could not be read - and imaged lives
#   /dynchello                       linked: imaged still serves
#   memuser hold &, then             memory low: a big file is NOT_NOW,
#   imagedask --paged /bigok 0 low   not copied (asked at a tick the
#                                    signal is on: the kernel's reclaim
#                                    turns it off and on - and again, up
#                                    to 5 times, until it is not now)
#   imagedask --paged /bigok 5       holds /bigok's file, paged, none of
#                                    it read; asks imaged 5 s on
#   (block_set_io_throttle: the system disk reads 512 bytes a second -
#    it has stopped answering, for fs's pager)
#                                    imaged refuses it in about 3 s (its
#                                    stall deadline), and says its version
#                                    at once after, the disk still stalled
#   imagedask --paged /bigload 5 load  the same for a Load whose image is
#                                    the clean object: refused in time
#   (the disk set free again)
#   imagedask --paged /bigload 0 load  the clean image read, not refused
#                                    for what it is
#   /bigok                           linked and run, its extra segment
#                                    too: nothing was left broken
#   (the disk reads 2 MB/s)
#   time /bigslow                    cold, 32 MiB: copied with no stall,
#                                    imaged saying WORKING to the shell
#                                    past its 10 s; it starts
#   (the disk reads 256 KB/s)
#   time /bigcrawl                   cold, 16 MiB: under 1 MiB between two
#                                    WORKINGs after 10 s - refused as too
#                                    slow, the queue not held (60 s at most
#                                    in any case); /dynchello starts after
#   ls /mnt; /mnt/usb/bad            the stick's bad program: the shell's
#                                    read fails, said
#   (the stick reads 512 bytes a second)
#   /mnt/usb/slow                    fails, in bounded time
#   (the stick set free again)
#   /dynchello                       linked, at once
#
# imaged is never started again (one "[imaged] ready"), no program is
# killed, and nothing stops.

set -u
IMAGE=$1
DISK=$2
LOG=$3
HERE=$4
TFSTOOL=$5
C_DIR=$6
IMAGEDASK=$7

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

keys() {
    python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"
}

[ -f "$DISK" ] || fail "no test disk at $DISK"
[ -f "$C_DIR/dynamic/chello" ] || fail "no $C_DIR/dynamic/chello (make libc-shared64)"
[ -f "$IMAGEDASK" ] || fail "no imagedask at $IMAGEDASK"

WORK=$(cd "$(dirname "$LOG")" && pwd)/$(basename "$LOG").work
rm -rf "$WORK"
mkdir -p "$WORK"

# The programs: chello, then random bytes to their size, with one more
# segment over those bytes: its PT_GNU_STACK header (or an empty PT_TLS)
# made a read-only
# PT_LOAD of all of them from 1 MiB on, at an address past the others -
# so imaged's linker reads every byte of them into the image, and a
# mapping of the file would be touched there. In a bad one, a marker at
# 3 MiB (a block's start: TaajFS's blocks are 4 KiB), inside that
# segment, for the block to be found on the disk's image. A marker of
# its own each.
python3 -I - "$C_DIR/dynamic/chello" "$WORK" <<'PY' || fail "cannot make the programs"
import os, struct, sys
program = open(sys.argv[1], "rb").read()
segment_at = 1 << 20
marker_at = 3 << 20
assert len(program) < segment_at
PT_LOAD, PT_TLS, PT_GNU_STACK = 1, 7, 0x6474E551
for name, size in (("bigok", 6 << 20), ("bigbad", 6 << 20), ("bigload", 6 << 20), ("bigslow", 32 << 20), ("bigcrawl", 16 << 20), ("bad", 6 << 20), ("slow", 6 << 20)):
    data = bytearray(program + os.urandom(size - len(program)))
    phoff, = struct.unpack_from("<Q", data, 32)
    entry, count = struct.unpack_from("<HH", data, 54)
    headers = [phoff + n * entry for n in range(count)]
    end = max(struct.unpack_from("<Q", data, h + 16)[0] + struct.unpack_from("<Q", data, h + 40)[0]
              for h in headers if struct.unpack_from("<I", data, h)[0] == PT_LOAD)
    # A header that says nothing: PT_GNU_STACK, or an empty PT_TLS (what
    # tools/build-libc-so.sh's programs have).
    stack = [h for h in headers if struct.unpack_from("<I", data, h)[0] == PT_GNU_STACK
             or (struct.unpack_from("<I", data, h)[0] == PT_TLS and struct.unpack_from("<Q", data, h + 40)[0] == 0)]
    assert stack, "chello has no PT_GNU_STACK nor empty PT_TLS header to make a segment of"
    vaddr = (end + (2 << 20) - 1) & ~((2 << 20) - 1)
    length = size - segment_at
    # p_type, p_flags (R), p_offset, p_vaddr, p_paddr, p_filesz, p_memsz, p_align
    struct.pack_into("<IIQQQQQQ", data, stack[0], PT_LOAD, 4, segment_at, vaddr, vaddr, length, length, 0x1000)
    if name.endswith("bad"):
        data[marker_at:marker_at + 32] = ("LOADER-SAFE-1 BAD BLOCK " + name).ljust(32, ".").encode()
    open(os.path.join(sys.argv[2], name), "wb").write(data)
PY

# break IMAGE NAME: the block of NAME's marker on the volume IMAGE
# changed, past the marker - as a bad block, or a disk made to hurt,
# would read.
break_block() {
    python3 -I - "$1" "$2" <<'PY' || fail "cannot change $2's block on $1"
import sys
data = bytearray(open(sys.argv[1], "rb").read())
marker = ("LOADER-SAFE-1 BAD BLOCK " + sys.argv[2]).ljust(32, ".").encode()
at = data.find(marker)
assert at >= 0 and data.find(marker, at + 1) < 0, "the marker is not on the volume once (compressed?)"
assert at % 4096 == 0, "the marker is not at a block's start"
for k in range(64, 128):
    data[at + k] ^= 0xFF
open(sys.argv[1], "wb").write(data)
PY
}

put() { # put VOLUME NAME FILE
    "$TFSTOOL" rm "$1" "$2" > /dev/null 2>&1
    "$TFSTOOL" put "$1" "$2" "$3" > /dev/null || fail "cannot put $2 on $1"
}
put "$DISK" dynchello "$C_DIR/dynamic/chello"
put "$DISK" imagedask "$IMAGEDASK"
put "$DISK" bigok "$WORK/bigok"
put "$DISK" bigbad "$WORK/bigbad"
put "$DISK" bigload "$WORK/bigload"
put "$DISK" bigslow "$WORK/bigslow"
put "$DISK" bigcrawl "$WORK/bigcrawl"
break_block "$DISK" bigbad

STICK=$WORK/stick.img
"$TFSTOOL" mkfs "$STICK" 8192 > "$WORK/mkfs.log" 2>&1 || { cat "$WORK/mkfs.log"; fail "tfstool could not make the stick"; }
put "$STICK" bad "$WORK/bad"
put "$STICK" slow "$WORK/slow"
break_block "$STICK" bad
"$TFSTOOL" fsck "$STICK" > "$WORK/fsck-bad.log" 2>&1 && fail "tfstool's fsck finds the changed stick whole: the block is not checked"

steps="see~~:in,use,at,/system: $(keys 'echo == bad ==') ret ~ $(keys '/bigbad') ret ~~"
steps="$steps $(keys 'echo == after-bad ==') ret ~ $(keys '/dynchello after bad') ret ~~"
steps="$steps $(keys 'echo == pressure ==') ret ~ $(keys 'memuser hold &') ret ~ next~~:memory,low $(keys 'with programs imagedask --paged /bigok 0 low') ret next~~:then,imaged $(keys 'kill %1') ret ~~"
steps="$steps $(keys 'echo == stalled ==') ret ~ $(keys 'with programs imagedask --paged /bigok 5') ret"
steps="$steps next:held !block_set_io_throttle,disk0,0,512,0,0,0,0 next~~:then,imaged !block_set_io_throttle,disk0,0,0,0,0,0,0 ~~"
steps="$steps $(keys 'echo == stalled-load ==') ret ~ $(keys 'with programs imagedask --paged /bigload 5 load') ret"
steps="$steps next:held !block_set_io_throttle,disk0,0,512,0,0,0,0 next~~:then,imaged !block_set_io_throttle,disk0,0,0,0,0,0,0 ~~"
steps="$steps $(keys 'echo == load-clean ==') ret ~ $(keys 'with programs imagedask --paged /bigload 0 load') ret next~~:then,imaged ~"
steps="$steps $(keys 'echo == bigok ==') ret ~ $(keys '/bigok whole') ret ~~"
steps="$steps $(keys 'echo == slow ==') ret ~ !block_set_io_throttle,disk0,0,2097152,0,0,0,0 $(keys 'time /bigslow slow') ret next~~:took ~ !block_set_io_throttle,disk0,0,0,0,0,0,0 ~"
steps="$steps $(keys 'echo == crawl ==') ret ~ !block_set_io_throttle,disk0,0,262144,0,0,0,0 $(keys 'time /bigcrawl crawl') ret next~~:took !block_set_io_throttle,disk0,0,0,0,0,0,0 ~ $(keys '/dynchello after crawl') ret ~~"
steps="$steps $(keys 'echo == stick-bad ==') ret ~ $(keys 'ls /mnt') ret see:TaajFS,at ~ $(keys '/mnt/usb/bad') ret ~~"
steps="$steps $(keys 'echo == stick-stalled ==') ret ~ !block_set_io_throttle,stick,0,512,0,0,0,0 $(keys 'time /mnt/usb/slow') ret ~~ ~~"
steps="$steps !block_set_io_throttle,stick,0,0,0,0,0,0 $(keys 'echo == again ==') ret ~ $(keys '/dynchello again') ret ~~"
steps="$steps $(keys 'echo == end ==') ret ~"

echo "Booting the PC: programs with a bad block, a system disk and a stick that stop answering (log: $LOG)..."
DISK="$DISK" SMP=2 KEYS="$steps" \
    QEMU_ARGS="-device qemu-xhci,id=xhci -drive if=none,id=stick,format=raw,file=$STICK -device usb-storage,bus=xhci.0,drive=stick" \
    "$HERE/qemu-boot.sh" "$IMAGE" "$LOG" 300 > /dev/null 2> "$LOG.err"

tr -d '\r' < "$LOG" > "$WORK/log"
part() { # part NAME: the lines after "== NAME ==", up to the next mark
    awk -v start="== $1 ==" '$0 == start || index($0, "> " start) && substr($0, length($0) - length(start) + 1) == start { on = 1; next } /(^|> )== [a-z-]+ ==$/ { on = 0 } on' "$WORK/log"
}
has() { # has NAME PATTERN WHY
    part "$1" | sed 's/^taaj:[^>]*> //' | grep -aEq "$2" || fail "$3"
}

grep -aEq 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "$WORK/log" && fail "the kernel stopped"
grep -aq '^== end ==$' "$WORK/log" || fail "the steps did not all run"
[ "$(grep -ac '\[imaged\] ready' "$WORK/log")" = 1 ] || fail "imaged was started more than once: it ended"
grep -aE '"imaged" (killed|ended|exited)' "$WORK/log" && fail "imaged ended"

# 1. A bad block in a program on the system disk: refused, said why;
# imaged lives on.
has bad 'a page of the program.s file could not be read from its disk' "/bigbad was not refused for its bad block"
has bad '\[imaged\] refused /+bigbad: a page of the program.s file could not be read from its disk' "imaged did not say why it refused /bigbad"
part bad | grep -aq '^Hello from C' && fail "/bigbad ran"
has after-bad '^Hello from C' "dynchello did not start after /bigbad: imaged did not live on"

# 1b. Memory runs low (memuser holds it): a big program's file is not
# read - NOT_NOW, at once - rather than copied into a machine short of
# memory.
has pressure '^memuser: holding [0-9]+ MiB, memory low' "memuser did not run memory low"
has pressure '^imagedask: /bigok: not now: memory runs low: a big program.s file is not read now \([0-9]+ ms\)$' "imaged did not answer NOT_NOW for a big file while memory ran low"

# 2. The system disk stopped answering while imaged copied /bigok:
# refused within imaged's deadlines, and imaged free at once after.
has stalled '^imagedask: /bigok: held \(6291456 bytes\)' "imagedask did not hold /bigok's file"
REFUSED=$(part stalled | sed -n 's/^.*imagedask: \/bigok: refused: \(.*\) (\([0-9]*\) ms)$/\2 \1/p' | head -1)
[ -n "$REFUSED" ] || fail "imaged did not refuse /bigok from the stalled disk: $(part stalled | grep -a 'imagedask' | tail -2)"
MS=${REFUSED%% *}
WHY=${REFUSED#* }
case "$WHY" in
    "the program's file did not come from its disk in time"*) ;;
    *) fail "/bigok from the stalled disk was refused for another reason: $WHY" ;;
esac
[ "$MS" -ge 2500 ] && [ "$MS" -le 9000 ] || fail "/bigok from the stalled disk was refused in $MS ms: not within imaged's 3 s stall and 8 s deadlines"
has stalled '^imagedask: then imaged speaks version [0-9]+, in [0-9]{1,3} ms$' "imaged did not answer at once after the stalled copy"
# A Load whose image is a clean object (a file service's, paged) on the
# stalled disk: read with a deadline, never mapped - refused in time;
# and with the disk free, read (whatever the link then says of
# libnone.so, it is no "did not come in time" nor "another program").
has stalled-load '^imagedask: /bigload: refused: an image whose pages did not come from their disk in time \(([3-9][0-9]{3}) ms\)$' "imaged did not refuse a Load whose clean image is on the stalled disk, within its stall deadline"
has stalled-load '^imagedask: then imaged speaks version [0-9]+, in [0-9]{1,3} ms$' "imaged did not answer at once after the stalled Load"
has load-clean '^imagedask: /bigload: (refused|not now): ' "imaged did not answer a Load with a clean image"
part load-clean | grep -aE 'imagedask: /bigload: refused: (an image imaged did not make|an image whose pages did not come|an image that could not be read)' && fail "imaged did not read a clean image for a Load"
has bigok '^Hello from C' "/bigok did not run once the disk answered again"

# 2b. A cold 32 MiB program on a disk that reads 2 MB/s - slow, working:
# no stall, so imaged copies it all, saying WORKING to the shell, which
# waits past its 10 s; it starts.
has slow '^Hello from C' "/bigslow did not start from the slow disk"
SLOW=$(part slow | sed -n 's/^took \([0-9]*\)\.[0-9]* s.*/\1/p' | head -1)
[ -n "$SLOW" ] || fail "time did not say how long /bigslow took"
[ "$SLOW" -ge 10 ] || fail "/bigslow took $SLOW s: the disk was not slow enough to need WORKING"
part slow | grep -aq 'imaged refused /bigslow\|\[imaged\] refused //*bigslow' && fail "imaged refused /bigslow"

# 2c. A cold 16 MiB program on a disk that reads 256 KB/s - crawling:
# after 10 s, under 1 MiB between two WORKINGs, so imaged refuses it as
# too slow rather than hold every other start behind it; one starts
# after.
has crawl 'under 0\.5 MiB a second: too slow to read while other starts wait' "imaged did not refuse /bigcrawl as too slow"
CRAWL=$(part crawl | sed -n 's/^took \([0-9]*\)\.[0-9]* s.*/\1/p' | head -1)
[ -n "$CRAWL" ] || fail "time did not say how long /bigcrawl took"
[ "$CRAWL" -ge 9 ] && [ "$CRAWL" -le 20 ] || fail "/bigcrawl was refused in $CRAWL s, not after its first 10 s"
part crawl | grep -aq '^Hello from C' || fail "dynchello did not start after /bigcrawl was refused"

# 3. The stick: its bad program refused by the read; its slow one fails
# in bounded time; the system's programs start after.
grep -aEq "\[mnt\] ready: usb\.disk's TaajFS at sectors 0 to [0-9]+, at /mnt/usb" "$WORK/log" || fail "mnt did not mount the stick's TaajFS at /mnt/usb"
part stick-bad | grep -aq '^Hello from C' && fail "the stick's bad program ran"
part stick-bad | grep -aEq 'run: /mnt/usb/bad |imaged refused /mnt/usb/bad' || fail "the stick's bad program was not refused"
part stick-stalled | grep -aq '^Hello from C' && echo "loader-safe-test: the stick's slow program ran (its stick set free in time)"
TOOK=$(part stick-stalled | sed -n 's/^took \([0-9]*\)\.[0-9]* s.*/\1/p' | head -1)
[ -n "$TOOK" ] || fail "time did not say how long the stalled stick's start took"
[ "$TOOK" -le 60 ] || fail "the stalled stick's start took $TOOK s"
has again '^Hello from C' "dynchello did not start after the stick stalled"

grep -aE '"(dynchello|bigok|imagedask|sh)" killed' "$WORK/log" && fail "a program was killed"
rm -f "$STICK" "$WORK/bigok" "$WORK/bigbad" "$WORK/bigload" "$WORK/bigslow" "$WORK/bigcrawl" "$WORK/bad" "$WORK/slow"
part stalled | grep -a 'imagedask\|\[imaged\]' | sed 's/^/loader-safe-test: /'
part stick-stalled | grep -av '^\[net\]\|^\[term\]' | sed 's/^/loader-safe-test (stick): /'
echo "loader-safe-test: a program with a bad block in a segment refused and imaged alive; a big file NOT_NOW while memory ran low; the system disk stalled: imaged refused a Prepare in $MS ms and a Load in time, and answered at once after; a Load's clean image read; a cold 32 MiB program from a 2 MB/s disk started in $SLOW s; a 16 MiB one from a 256 KB/s disk refused as too slow in $CRAWL s; a stick's bad program refused, its stalled one failed in $TOOK s, and programs started after"
exit 0
