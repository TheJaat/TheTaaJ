#!/bin/sh
# clib-part-test.sh - one part of clib's checks, alone, in a boot
# (webkit-1; eintr-test.sh's way, for any part clib names).
#
#   usage: clib-part-test.sh ARCH IMAGE DISK LOG SCRIPTS CLIB PART FUNCTION...
#
# ARCH x86_64 or aarch64; IMAGE the kernel's (the ISO, or AArch64's
# image); DISK where the test disk is made; LOG the boot's log; SCRIPTS
# kernel64/scripts (qemu-boot.sh, aarch64-boot.sh, key-names.py); CLIB
# libc/programs/clib.c built for ARCH, put on the disk as `pclib` - so a
# libc changed and clib linked again is tested without a new image.
# TheTaaJ runs `with programs pclib PART`, which prints "PART: N checks,
# all passed"; N must be at least the check( calls written in the
# FUNCTIONs of clib.c that PART runs.
#
# With CLIB_FAT=1 (box-allowlist-1), a small FAT volume is a second disk
# (virtio, as mnt-test.sh's first boot), so the machine's mnt service
# has a volume, and clib is put on the disk a second time as `fileman`:
# the test disk trusts no key, so the shell gives a program the
# compiled-in manifest of its name, and fileman's asks "mnt" and
# "init". `fileman held-probe` runs clib's `held` with a starter that
# holds mnt, which a child in a tree of its own must not be given.

set -u
[ $# -ge 8 ] || { echo "usage: clib-part-test.sh ARCH IMAGE DISK LOG SCRIPTS CLIB PART FUNCTION..."; exit 2; }
ARCH=$1
IMAGE=$2
DISK=$3
LOG=$4
HERE=$5
CLIB=$6
PART=$7
shift 7
ROOT=$(cd "$(dirname "$0")/.." && pwd)
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}
keys() { python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"; }

rm -f "$DISK"
"$TFSTOOL" mkfs "$DISK" 2048 > /dev/null && truncate -s 16M "$DISK" || fail "cannot make the disk"
"$TFSTOOL" put "$DISK" pclib "$CLIB" > /dev/null || fail "cannot put clib on the disk"

FAT_ARGS=
if [ "${CLIB_FAT:-0}" = 1 ]; then
    rm -f "$DISK.fat"
    mkfs.fat -F 32 -C -n TAAJMNT "$DISK.fat" 65536 > /dev/null || fail "mkfs.fat could not make the FAT volume"
    FAT_ARGS="-drive file=$DISK.fat,format=raw,if=none,id=m0 -device virtio-blk-pci,drive=m0"
    "$TFSTOOL" put "$DISK" fileman "$CLIB" > /dev/null || fail "cannot put clib on the disk as fileman"
fi

steps="$(keys "echo == $PART ==") ret ~ $(keys "with programs pclib $PART") ret ~~"
[ "${CLIB_FAT:-0}" = 1 ] && steps="$steps $(keys 'fileman held-probe') ret ~~"
steps="$steps $(keys 'echo == end ==') ret ~ $(keys 'echo done') ret ~"

echo "Booting $ARCH for clib's $PART checks (log: $LOG)..."
if [ "$ARCH" = aarch64 ]; then
    KEYS="$steps" QEMU_ARGS="-drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 $FAT_ARGS" \
        "$HERE/aarch64-boot.sh" "$IMAGE" "$LOG" 60
else
    DISK="$DISK" KEYS="$steps" QEMU_ARGS="$FAT_ARGS" "$HERE/qemu-boot.sh" "$IMAGE" "$LOG" 60
fi
rm -f "$DISK.fat"

TEXT=$(tr -d '\r' < "$LOG")
echo "$TEXT" | grep -aq '^== end ==$' || fail "the steps did not all run"
echo "$TEXT" | grep -a 'clib: FAILED' | head -20
WRITTEN=0
for function in "$@"; do
    count=$(awk -v name="$function" '$0 ~ "^static (void|int) " name "\\(" { on = 1 } on && /^}/ { exit } on' "$ROOT/libc/programs/clib.c" | grep -c 'check(')
    [ "$count" -gt 0 ] || fail "no checks found in $function"
    WRITTEN=$((WRITTEN + count))
done
CHECKS=$(echo "$TEXT" | sed -n "s/^$PART: \([0-9][0-9]*\) checks, all passed.*/\1/p" | head -1)
[ -n "$CHECKS" ] || fail "the $PART checks did not all pass"
[ "$CHECKS" -ge "$WRITTEN" ] || fail "only $CHECKS $PART checks ran, of at least $WRITTEN"
echo "$TEXT" | grep -aq '"pclib" exited with code 0' || fail "pclib did not exit with code 0"
if [ "${CLIB_FAT:-0}" = 1 ]; then
    echo "$TEXT" | grep -aqE '^clib: held:( .*)? mnt( |$)' || fail "clib as fileman did not hold mnt, so the box's check proved nothing"
    echo "$TEXT" | grep -aqE '^held-probe: [0-9]+ checks, all passed' || fail "the held checks with a starter holding mnt did not all pass"
fi
echo "$TEXT" | grep -aiE 'panicked at|kernel panic|page fault in kernel|CPU EXCEPTION' && fail "the kernel failed"
echo "clib $PART ($ARCH): $CHECKS checks passed"
