#!/bin/sh
# mesa-test.sh - Mesa on TheTaaJ (K230, mesa-2): osmesa-test, Mesa
# 25.0.7's softpipe behind OSMesa built static for TheTaaJ
# (tools/build-mesa.sh), run in a boot. It draws a triangle with OpenGL
# into its own memory and checks the picture - its corners, its middle,
# and the whole picture's hash against the one the same Mesa gives on
# Linux (make mesa-host).
#
#   usage: mesa-test.sh ARCH IMAGE DISK LOG PROGRAM GLSPIN
#
#   ARCH     x86_64 or aarch64
#   IMAGE    the ISO (x86_64) or the kernel image (aarch64)
#   DISK     the disk to make and boot with
#   PROGRAM  osmesa-test, built for ARCH
#   GLSPIN   glspin (mesa-3), built for ARCH
#
# The steps:
#
#   osmesa-test     "[osmesa-test] softpipe, ... hash a8574d7c2aa91e15",
#                   its times (not checked: only said), "[osmesa-test] ok",
#                   and exit 0
#   glspin --still --frames N --driver softpipe
#                   (mesa-3) GL in a window: a turning cube, on softpipe
#                   (where llvmpipe is built too, glspin's default:
#                   llvmpipe-test.sh tests that, k230-llvmpipe-1),
#                   its first frame drawn into the window's pixels and
#                   held; its hash said must be the host's (AArch64's
#                   own: below), and so must the window's pixels on the
#                   screen (two pictures taken, glspin-check.py); g: it
#                   turns, N frames timed (the frames a second: said,
#                   not checked), paced by the display's answers to its
#                   frame requests (window-frames-1): none drawn over
#                   unseen; Alt+F9 minimises it - its frames answered
#                   throttled ("not seen"), Alt+Tab brings it back -
#                   shown again; t: N more paced by the tick, as before
#                   window-frames-1 (said, to compare); Alt+F8, Left, Enter: the window
#                   manager's resize by keys - glspin draws at the new
#                   size (a picture: the clear colour all round a box
#                   of that size); Alt+F4: the close event - "[glspin]
#                   closed" and exit 0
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
GLSPIN=$6
# Here, beside the port, not in kernel64/scripts with the other boot
# tests: it tests TheTaaJ's port, and needs no kernel change - but it
# boots with the kernel's scripts.
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
HERE=$ROOT/kernel/kernel64/scripts
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
# The host's picture: ports/mesa/osmesa-test.c's EXPECTED_HASH.
HASH=a8574d7c2aa91e15
# glspin's first frame on the host (make mesa-host: "[glspin] headless
# 640x480: first frame hash ..."), as the BGRA bytes OSMesa writes...
GLSPIN_HASH=9cced2df7a55f9e8
# ...and as the screen shows it: glspin-check.py's hash of the same
# picture (`glspin-check.py hash build/mesa/host/glspin.ppm`), RGB, the
# resize grip's corner left out.
SCREEN_HASH=13dcec1ab5bdce42
# On AArch64 one pixel of the frame differs from the host's: (404, 255),
# red 167 for 166 (mesa-3's Bugs, 3: clang likely fuses multiplies and adds on
# AArch64, likely in Mesa's lighting), so its own two hashes, from its
# boots, each the same in every boot. The triangle of osmesa-test, with
# no lighting, is the host's on both.
if [ "$ARCH" = aarch64 ]; then
    GLSPIN_HASH=f4cd6e0732737f4d
    SCREEN_HASH=437a0cf8b0518613
fi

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
[ -f "$GLSPIN" ] || fail "no $GLSPIN: make mesa64 (or mesa-aarch64) first"
rm -f "$DISK" "$LOG".*.ppm
# 160 MiB: osmesa-test and glspin are 13 MB each with softpipe alone
# (all of Mesa's GL and GLSL, static), 54 MB with llvmpipe and LLVM in
# them (k230-llvmpipe-1, the PC's).
"$TFSTOOL" mkfs "$DISK" 40960 > /dev/null && truncate -s 160M "$DISK" || fail "cannot make the disk"
"$TFSTOOL" put "$DISK" osmesa-test "$PROGRAM" > /dev/null || fail "cannot put osmesa-test on the disk"
"$TFSTOOL" put "$DISK" glspin "$GLSPIN" > /dev/null || fail "cannot put glspin on the disk"

# Frames timed: emulated (AArch64), a frame takes about 80 ms,
# fifteen times the PC's under KVM.
if [ "$ARCH" = aarch64 ]; then FRAMES=20; else FRAMES=200; fi
steps="$(keys 'osmesa-test') ret ~~"
# The window's pictures: the pointer moved off it first, to the
# screen's top-left corner (it starts in the middle, where the window
# opens); each picture taken twice, as cwindow-test does, since the
# frame may follow its log line by a tick.
steps="$steps $(keys "glspin --still --frames $FRAMES --driver softpipe") ret see~~:[glspin],still:,g,goes,on"
if [ "$ARCH" = aarch64 ]; then
    # The tablet's place, absolute (gui-test.sh's `go`).
    steps="$steps @use,Tablet @at,0,0"
else
    # The PS/2 mouse's steps, 120 at most each: past the corner, where
    # it stops.
    steps="$steps !mouse_move,-120,-120 !mouse_move,-120,-120 !mouse_move,-120,-120 !mouse_move,-120,-120 !mouse_move,-120,-120"
fi
steps="$steps !screendump,$LOG.1.ppm !screendump,$LOG.1b.ppm"
steps="$steps $(keys 'g') see~~:[glspin],$FRAMES,frames"
# window-frames-1: minimised, its frame requests answered throttled;
# back, shown again; then N frames paced by the tick, to compare.
steps="$steps alt-f9 see~~:[glspin],not,seen alt-tab see~~:[glspin],seen,again"
steps="$steps t see~~:[glspin],paced,by,the,tick:,$FRAMES,frames"
steps="$steps alt-f8 left kp_enter next:[glspin],resized !screendump,$LOG.2.ppm !screendump,$LOG.2b.ppm"
steps="$steps alt-f4 see~~:[glspin],closed"
steps="$steps $(keys 'echo done') ret ~"

echo "Booting $ARCH to draw with Mesa (log: $LOG)..."
if [ "$ARCH" = aarch64 ]; then
    # Emulated: the picture takes a while (softpipe interprets the
    # shaders, and TCG the instructions). A screen, a keyboard and a
    # tablet for glspin's window (mesa-3), as aarch64-gui-test has.
    SCREEN=1 KEYS="$steps" SLOTS=2 QEMU_ARGS="-smp 2 -drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 \
-device ramfb -device virtio-keyboard-device -device virtio-tablet-device" \
        "$HERE/aarch64-boot.sh" "$IMAGE" "$LOG" 300
else
    DISK="$DISK" SMP=2 KEYS="$steps" "$HERE/qemu-boot.sh" "$IMAGE" "$LOG" 120
fi

said '\[shell\] line: "osmesa-test"' "the keys did not reach the shell"
grep -aE '\[osmesa-test\] (error: )?FAIL' "$LOG" && fail "osmesa-test failed a check"
grep -aE '"osmesa-test" (ended by signal|exited with code [1-9])' "$LOG" && fail "osmesa-test did not end well"
said '\[osmesa-test\] softpipe, 3\.3 \(Compatibility Profile\) Mesa 25\.0\.7: 64x64' \
    "osmesa-test did not say what it drew (softpipe, GL 3.3, 64x64)"
said "\\[osmesa-test\\] .* hash $HASH" "the picture's hash is not the host's ($HASH)"
said '^\[osmesa-test\] ok' "osmesa-test did not end with ok"
said '"osmesa-test" exited with code 0' "osmesa-test did not exit with 0"
said '\[shell\] line: "glspin --still' "the shell did not get its keys back after osmesa-test"
grep -a 'has not answered for' "$LOG" && fail "a service stopped answering during the test"
times=$(grep -a '\[osmesa-test\] times:' "$LOG" | head -1 | sed 's/.*times: //' | tr -d '\r')
echo "Mesa on TheTaaJ ($ARCH): softpipe drew the triangle, its hash the host's ($HASH); $times"

# glspin (mesa-3): GL in a window.
grep -aE '\[glspin\] (error: )?FAIL' "$LOG" && fail "glspin failed"
grep -aE '"glspin" (ended by signal|exited with code [1-9])' "$LOG" && fail "glspin did not end well"
said '\[display\] window [0-9]+ "glspin" opened, 640x480' "glspin's window did not open (640x480)"
said "\\[glspin\\] window 640x480, .*: first frame hash $GLSPIN_HASH" \
    "glspin's first frame is not the one expected (hash $GLSPIN_HASH)"
# The first frame on the screen, its every pixel: one of the two
# pictures.
python3 -I "$ROOT/ports/mesa/glspin-check.py" "$LOG.1.ppm" 640x480 "$SCREEN_HASH" > "$LOG.check" 2>&1 \
    || python3 -I "$ROOT/ports/mesa/glspin-check.py" "$LOG.1b.ppm" 640x480 "$SCREEN_HASH" > "$LOG.check" 2>&1 \
    || fail "the first frame on the screen: $(cat "$LOG.check")"
cat "$LOG.check"
said "\\[glspin\\] $FRAMES frames, 640x480: " "glspin did not turn $FRAMES frames"
# Paced by the display's answers (window-frames-1): every frame waited
# for the last to be shown, so none was drawn over unseen; at least one
# was shown (how many a second is said, not checked).
said "\\[glspin\\] $FRAMES frames, 640x480: .* \\([1-9][0-9]* shown, 0 discarded\\)" \
    "glspin's frames were not all shown (paced by the display's answers, none should be discarded)"
said '\[glspin\] not seen: the display answers its frames throttled' "minimised (Alt+F9), glspin's frames were not answered throttled"
said '\[glspin\] seen again' "brought back (Alt+Tab), glspin's frames were not shown again"
said "\\[glspin\\] paced by the tick: $FRAMES frames, 640x480: " "glspin did not turn $FRAMES frames paced by the tick"
SIZE=$(grep -aoE '\[glspin\] resized [0-9]+x[0-9]+' "$LOG" | tail -n 1 | sed 's/.* //')
[ -n "$SIZE" ] || fail "glspin was not resized (Alt+F8)"
said "\\[display\\] window [0-9]+ resized to $SIZE" "the display did not take glspin's new pixels ($SIZE)"
python3 -I "$ROOT/ports/mesa/glspin-check.py" "$LOG.2.ppm" "$SIZE" > "$LOG.check" 2>&1 \
    || python3 -I "$ROOT/ports/mesa/glspin-check.py" "$LOG.2b.ppm" "$SIZE" > "$LOG.check" 2>&1 \
    || fail "the resized window on the screen: $(cat "$LOG.check")"
cat "$LOG.check"
said '\[glspin\] closed' "glspin did not close its window (Alt+F4)"
said '"glspin" exited with code 0' "glspin did not exit with 0"
said '\[shell\] line: "echo done"' "the shell did not get its keys back after glspin"
glspin=$(grep -a "\\[glspin\\] $FRAMES frames" "$LOG" | head -1 | sed 's/.*\[glspin\] //' | tr -d '\r')
ticked=$(grep -a "\\[glspin\\] paced by the tick: $FRAMES frames" "$LOG" | head -1 | sed 's/.*\[glspin\] //' | tr -d '\r')
echo "GL in a window ($ARCH): glspin's first frame on the screen to the pixel (hash $SCREEN_HASH); $glspin"
echo "  and $ticked"
exit 0
