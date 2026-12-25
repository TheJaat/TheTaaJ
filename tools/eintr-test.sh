#!/bin/sh
# eintr-test.sh - EINTR (eintr-1): a call that waits, and a signal's
# handler, by POSIX's rule per handler - clib's interrupted_calls, alone.
#
#   usage: eintr-test.sh ARCH IMAGE DISK LOG SCRIPTS CLIB
#
# ARCH x86_64 or aarch64; IMAGE the kernel's (the ISO, or AArch64's
# image); DISK where the test disk is made; LOG the boot's log; SCRIPTS
# kernel64/scripts (qemu-boot.sh, aarch64-boot.sh, key-names.py); CLIB
# libc/programs/clib.c built for ARCH, put on the disk as `eclib` - so a
# libc changed and clib linked again is tested without a new image.
# TheTaaJ runs `with programs eclib eintr`:
#
#   - a pipe's read: EINTR after a handler without SA_RESTART; with
#     SA_RESTART it goes on and reads; an ignored SIGUSR1, and SIGCHLD,
#     SIGWINCH and SIGURG at their defaults, never interrupt it;
#   - a pipe's write: full, EINTR; filling it, the count of what went;
#   - nanosleep (the time left) and poll: EINTR with SA_RESTART too;
#   - sem_wait as read; sem_timedwait EINTR with SA_RESTART too;
#   - waitpid: EINTR without SA_RESTART, the child's end with it;
#   - standard input, a pipe a child reads: EINTR;
#   - signal() installs with SA_RESTART; siginterrupt changes it.

set -u
ARCH=$1
IMAGE=$2
DISK=$3
LOG=$4
HERE=$5
CLIB=$6
ROOT=$(cd "$(dirname "$0")/.." && pwd)
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}
keys() { python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"; }

rm -f "$DISK"
"$TFSTOOL" mkfs "$DISK" 2048 > /dev/null && truncate -s 16M "$DISK" || fail "cannot make the disk"
"$TFSTOOL" put "$DISK" eclib "$CLIB" > /dev/null || fail "cannot put clib on the disk"

steps="$(keys 'echo == eintr ==') ret ~ $(keys 'with programs eclib eintr') ret ~~"
steps="$steps $(keys 'echo == end ==') ret ~ $(keys 'echo done') ret ~"

echo "Booting $ARCH to check EINTR after a signal's handler (log: $LOG)..."
if [ "$ARCH" = aarch64 ]; then
    KEYS="$steps" QEMU_ARGS="-drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0" \
        "$HERE/aarch64-boot.sh" "$IMAGE" "$LOG" 60
else
    DISK="$DISK" KEYS="$steps" "$HERE/qemu-boot.sh" "$IMAGE" "$LOG" 60
fi

TEXT=$(tr -d '\r' < "$LOG")
echo "$TEXT" | grep -aq '^== end ==$' || fail "the steps did not all run"
echo "$TEXT" | grep -a 'clib: FAILED' | head -20
# At least every check( written in interrupted_calls (one in a loop runs
# more than once).
WRITTEN=$(awk '/^static void interrupted_calls\(void\)/ { on = 1 } on && /^}/ { exit } on' "$ROOT/libc/programs/clib.c" | grep -c 'check(')
CHECKS=$(echo "$TEXT" | sed -n 's/^eintr: \([0-9][0-9]*\) checks, all passed.*/\1/p' | head -1)
[ -n "$CHECKS" ] || fail "the EINTR checks did not all pass"
[ "$CHECKS" -ge "$WRITTEN" ] || fail "only $CHECKS EINTR checks ran, of at least $WRITTEN"
echo "$TEXT" | grep -aq '"eclib" exited with code 0' || fail "eclib did not exit with code 0"
echo "$TEXT" | grep -aiE 'panicked at|kernel panic|page fault in kernel|CPU EXCEPTION' && fail "the kernel failed"
echo "EINTR ($ARCH): $CHECKS checks passed - a handler without SA_RESTART ends a pipe's read and write, waitpid, sem_wait and standard input's read; with it they go on; nanosleep, poll and sem_timedwait end either way; ignored and quiet signals end nothing"
