#!/bin/sh
# cpbig-test.sh - a big copy on TheTaaJ (cp-big-1, journal entry NNN):
# `cp` of a 16 MiB file, how many commits it made and how long it took,
# and that the copy is the file, byte for byte.
#
#   usage: cpbig-test.sh ISO WORK CP WRITE WC CREAD [MAX_COMMITS]
#
# One CPU, KVM where there is one (TAAJ_ACCEL), 512 MiB, a disk of
# 256 MiB (TaajFS, 65536 blocks) as virtio-blk-pci with cache=unsafe:
# the program CP as bin/cp, WRITE as bin/write, WC as bin/wc and CREAD
# (libc/programs/cread.c) as bin/cread. After the copy, `wc` reads the
# file through, timed: reading alone (cp-big-2); then `cread` reads it
# as C does, one fread of it all and read() of 1 MiB at a time, timed,
# each said bytes and hash the file's (fread-big-1). The commits are
# counted by the stamps of two files written before and after the copy:
# a commit raises the volume's stamp by one, and a file keeps the stamp
# of the commit that wrote it. Others' commits in between are counted
# too (the audit and system logs'), and the files they wrote listed.
# With MAX_COMMITS, more is a failure; the time is printed, never
# checked.
set -u
ISO=$1
WORK=$2
CP=$3
WRITE=$4
WC=$5
CREAD=$6
MAX_COMMITS=${7:-}
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
SIZE_MIB=16
mkdir -p "$WORK"
DISK=$WORK/disk
# The disk and the files are big: gone when the script ends, however it ends.
trap 'rm -f "$DISK" "$WORK/big" "$WORK/copy"' EXIT

fail() {
    echo "FAIL: $1"
    exit 1
}
keys() { python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"; }

# Bytes that differ in every block, so a block in the wrong place shows.
python3 -I -c "
import sys, random
r = random.Random(115)
sys.stdout.buffer.write(bytes(r.getrandbits(8) for _ in range($SIZE_MIB << 20)))
" > "$WORK/big" || fail "cannot make the file"
rm -f "$DISK"
"$TFSTOOL" mkfs "$DISK" 65536 > /dev/null && truncate -s 256M "$DISK" && "$TFSTOOL" mkdir "$DISK" bin > /dev/null \
    && "$TFSTOOL" put "$DISK" bin/cp "$CP" > /dev/null && "$TFSTOOL" put "$DISK" bin/write "$WRITE" > /dev/null && "$TFSTOOL" put "$DISK" bin/wc "$WC" > /dev/null && "$TFSTOOL" put "$DISK" bin/cread "$CREAD" > /dev/null \
    && "$TFSTOOL" put "$DISK" big "$WORK/big" > /dev/null || fail "cannot make the disk"

STEPS="$(keys 'with files write m1 before') ret ~ $(keys 'time with files cp big copy') ret ~~ $(keys 'with files write m2 after') ret ~ \
$(keys 'time with files wc big') ret ~~ $(keys 'time with files cread fread big') ret ~~ \
$(keys 'time with files cread read big') ret ~~ $(keys 'echo == end ==') ret ~"
DISK="$DISK" SMP=1 MEMORY=512M KEYS="$STEPS" "$SCRIPTS/qemu-boot.sh" "$ISO" "$WORK/cpbig.log" 600 > /dev/null 2>&1
tr -d '\r' < "$WORK/cpbig.log" > "$WORK/cpbig.log.text"
grep -aEq 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "$WORK/cpbig.log.text" && fail "$(grep -aE 'PANIC|EXCEPTION|STOPPED' "$WORK/cpbig.log.text" | head -1)"
grep -aq '^== end ==$' "$WORK/cpbig.log.text" || fail "the run did not finish (log: $WORK/cpbig.log.text)"
grep -aq "copy: $((SIZE_MIB << 20)) bytes" "$WORK/cpbig.log.text" || fail "cp did not say it copied $((SIZE_MIB << 20)) bytes"
grep -aq "big: .* $((SIZE_MIB << 20)) bytes" "$WORK/cpbig.log.text" || fail "wc did not count $((SIZE_MIB << 20)) bytes"
HASH=$(python3 -I -c "
import sys
h = 0xcbf29ce484222325
for b in open(sys.argv[1], 'rb').read():
    h = ((h ^ b) * 0x100000001b3) & 0xffffffffffffffff
print('%016x' % h)
" "$WORK/big")
for how in fread read; do
    grep -aq "^cread $how: $((SIZE_MIB << 20)) bytes, fnv $HASH" "$WORK/cpbig.log.text" || fail "cread $how did not read the file's $((SIZE_MIB << 20)) bytes (fnv $HASH)"
done

"$TFSTOOL" get "$DISK" copy > "$WORK/copy" || fail "no copy on the disk"
cmp -s "$WORK/big" "$WORK/copy" || fail "the copy is not the file"
stamp() { "$TFSTOOL" dump "$DISK" | sed -n "s/^    $1 .* stamp \([0-9]*\) .*/\1/p"; }
M1=$(stamp m1)
M2=$(stamp m2)
[ -n "$M1" ] && [ -n "$M2" ] || fail "no stamps for m1 and m2"
# Between the marks: the copy's commits, and others' - the audit log's
# line for each program started with files (cp's and m2's write), and
# the system log's, which the log service appends on a timer. The
# others' are not taken away: the log's depend on the time, not on cp.
COMMITS=$((M2 - M1 - 1))
# Every file a commit in between wrote last, with its stamp: what else
# committed while cp ran (the volume's other writers), and the copy's
# own stamp - its last write.
"$TFSTOOL" dump "$DISK" | awk -v a="$M1" -v b="$M2" '/ stamp [0-9]+ / { for (i = 1; i < NF; i++) if ($i == "stamp" && $(i + 1) > a && $(i + 1) < b) print "  written in between: " $1 " stamp " $(i + 1) }' 
TOOK=$(grep -a "^took [0-9.]* s" "$WORK/cpbig.log.text" | sed -n 1p)
READ_TOOK=$(grep -a "^took [0-9.]* s" "$WORK/cpbig.log.text" | sed -n 2p | sed 's/;.*//')
FREAD_TOOK=$(grep -a "^took [0-9.]* s" "$WORK/cpbig.log.text" | sed -n 3p | sed 's/;.*//')
CREAD_TOOK=$(grep -a "^took [0-9.]* s" "$WORK/cpbig.log.text" | sed -n 4p | sed 's/;.*//')
echo "cp of $SIZE_MIB MiB: $COMMITS commits between the marks (2 of them the audit log's, some the system log's), ${TOOK:-no time said}; the copy is the file"
echo "wc of $SIZE_MIB MiB (reading alone): ${READ_TOOK:-no time said}"
echo "C, one fread of $SIZE_MIB MiB: ${FREAD_TOOK:-no time said}; read() of 1 MiB at a time: ${CREAD_TOOK:-no time said}; the file's bytes both ways"
[ -z "$MAX_COMMITS" ] || [ "$COMMITS" -le "$MAX_COMMITS" ] || fail "$COMMITS commits, more than $MAX_COMMITS"
