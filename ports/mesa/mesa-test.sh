#!/bin/sh
# mesa-test.sh - Mesa on TheTaaJ (K230, mesa-2): osmesa-test, Mesa
# 25.0.7's softpipe behind OSMesa built static for TheTaaJ
# (tools/build-mesa.sh), run in a boot. It draws a triangle with OpenGL
# into its own memory and checks the picture - its corners, its middle,
# and the whole picture's hash against the one the same Mesa gives on
# Linux (make mesa-host).
#
#   usage: mesa-test.sh ARCH IMAGE DISK LOG PROGRAM
#
#   ARCH     x86_64 or aarch64
#   IMAGE    the ISO (x86_64) or the kernel image (aarch64)
#   DISK     the disk to make and boot with
#   PROGRAM  osmesa-test, built for ARCH
#
# The steps:
#
#   osmesa-test     "[osmesa-test] softpipe, ... hash a8574d7c2aa91e15",
#                   its times (not checked: only said), "[osmesa-test] ok",
#                   and exit 0
#   echo done
#
# The whole of Mesa's path runs: the GL API, the state tracker, the
# GLSL compiler and NIR (for the fixed function's shaders), the draw
# module and softpipe's rasteriser - with TheTaaJ's libc under it (its
# maths, malloc, threads' TLS for the current context, C11's once and
# mutexes).

set -u
ARCH=$1
IMAGE=$2
DISK=$3
LOG=$4
PROGRAM=$5
# Here, beside the port, not in kernel64/scripts with the other boot
# tests: it tests TheTaaJ's port, and needs no kernel change - but it
# boots with the kernel's scripts.
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
HERE=$ROOT/kernel/kernel64/scripts
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
# The host's picture: ports/mesa/osmesa-test.c's EXPECTED_HASH.
HASH=a8574d7c2aa91e15

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

said() {
    grep -aEq "$1" "$LOG" || fail "$2"
}

keys() {
    python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"
}

[ -f "$PROGRAM" ] || fail "no $PROGRAM: make mesa64 (or mesa-aarch64) first"
rm -f "$DISK"
# 24 MiB: osmesa-test is 13 MB (all of Mesa's GL, GLSL and softpipe).
"$TFSTOOL" mkfs "$DISK" 6144 > /dev/null && truncate -s 24M "$DISK" || fail "cannot make the disk"
"$TFSTOOL" put "$DISK" osmesa-test "$PROGRAM" > /dev/null || fail "cannot put osmesa-test on the disk"

steps="$(keys 'osmesa-test') ret ~~"
steps="$steps $(keys 'echo done') ret ~"

echo "Booting $ARCH to draw with Mesa (log: $LOG)..."
if [ "$ARCH" = aarch64 ]; then
    # Emulated: the picture takes a while (softpipe interprets the
    # shaders, and TCG the instructions).
    KEYS="$steps" SLOTS=2 QEMU_ARGS="-smp 2 -drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0" \
        "$HERE/aarch64-boot.sh" "$IMAGE" "$LOG" 120
else
    DISK="$DISK" SMP=2 KEYS="$steps" "$HERE/qemu-boot.sh" "$IMAGE" "$LOG" 60
fi

said '\[shell\] line: "osmesa-test"' "the keys did not reach the shell"
grep -a '\[osmesa-test\] FAIL' "$LOG" && fail "osmesa-test failed a check"
grep -aE '"osmesa-test" (ended by signal|exited with code [1-9])' "$LOG" && fail "osmesa-test did not end well"
said '\[osmesa-test\] softpipe, 3\.3 \(Compatibility Profile\) Mesa 25\.0\.7: 64x64' \
    "osmesa-test did not say what it drew (softpipe, GL 3.3, 64x64)"
said "\\[osmesa-test\\] .* hash $HASH" "the picture's hash is not the host's ($HASH)"
said '^\[osmesa-test\] ok' "osmesa-test did not end with ok"
said '"osmesa-test" exited with code 0' "osmesa-test did not exit with 0"
said '\[shell\] line: "echo done"' "the shell did not get its keys back"
grep -a 'has not answered for' "$LOG" && fail "a service stopped answering during the test"
times=$(grep -a '\[osmesa-test\] times:' "$LOG" | head -1 | sed 's/.*times: //' | tr -d '\r')
echo "Mesa on TheTaaJ ($ARCH): softpipe drew the triangle, its hash the host's ($HASH); $times"
exit 0
