#!/bin/sh
# virgl-test.sh - programs' 3D contexts on the host's GPU (K229,
# k229-virgl-1; `make virgl64-test`, run only with TAAJ_GPU).
#
#   usage: virgl-test.sh IMAGE DISK LOG
#
# One boot of the PC whose screen is a virtio GPU with VIRGL (QEMU's
# virtio-gpu-gl-pci, drawn by egl-headless on the host's GL: d3d12 on
# WSL2, else what the render node has). The Makefile passes the device's
# and display's arguments (TAAJ_GPU_DEVICE, TAAJ_GPU_HEADLESS) and the GL
# driver's environment (TAAJ_GPU_ENV). At the shell:
#
#   virglcheck     a context of its own: a clear and a copy done by the
#                  host and read back to the pixel, then every refusal
#                  (another's resources, the screen's, bad sizes,
#                  commands not carried) and 200 timed frames
#   GALLIUM_DRIVER=softpipe glspin --headless --frames 200 /tmp/soft.ppm
#                  (GLSPIN=yes: Mesa built, glspin on the disk) Mesa on
#                  the CPU: its first frame, written, and 200 timed
#   glspin --headless --frames 200 --compare /tmp/soft.ppm
#                  Mesa's virgl on the host's GPU through the driver's
#                  gpu3d channel: the same frame, its pixels counted
#                  against softpipe's, and 200 timed
#   (k229-compose-1, the screen composed on the GPU)
#   GALLIUM_DRIVER=softpipe glspin --still
#                  glspin's first frame in a window, drawn and composed
#                  on the CPU: the screen's picture taken (screendump)
#   glspin --still --mark-memory
#                  the same drawn with virgl, its texture shared with
#                  the display and blitted into the screen by the GPU
#                  driver's compositor - the window's own memory filled
#                  with magenta once that is so, and the frame presented
#                  again: the screen's picture taken, and compared with
#                  softpipe's (glspin-check.py compare: the edge rule of
#                  virgl-1's bug 7, and no magenta)
#   GALLIUM_DRIVER=softpipe glspin --frames 200, then
#   TAAJ_GLWINDOW_READBACK=1 glspin --frames 200, then
#   glspin --frames 200
#                  200 frames in a window each: softpipe, virgl copied
#                  back into the window's memory (as before this step),
#                  virgl kept on the GPU - each one's frame time and how
#                  many were shown a second
#
# Checked: the driver took VIRGL and its capability set; virglcheck's
# verdict; both its contexts closed and freed when it ended; the
# display's screen shown on the same device (its 2D path, unchanged);
# no service stopped answering.
set -u
IMAGE=$1
DISK=$2
LOG=$3
HERE=$(cd "$(dirname "$0")/.." && pwd)/kernel/kernel64/scripts

fail() {
    echo "FAIL: $1 (log: $2)"
    exit 1
}

keys() {
    python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1" "$LOG"
}

echo "Booting x86_64 with a virtio GPU with VIRGL ($TAAJ_GPU_DEVICE $TAAJ_GPU_HEADLESS${TAAJ_GPU_ENV:+, $TAAJ_GPU_ENV}) (log: $LOG)..."
# shellcheck disable=SC2086 # TAAJ_GPU_ENV is words: NAME=VALUE ...
steps="$(keys 'virglcheck') ret ~~"
if [ "${GLSPIN:-}" = yes ]; then
    steps="$steps $(keys 'GALLIUM_DRIVER=softpipe glspin --headless --frames 200 /tmp/soft.ppm') ret ~~"
    steps="$steps $(keys 'glspin --headless --frames 200 --compare /tmp/soft.ppm') ret ~~"
    # k229-compose-1: in a window. The pointer moved off it first, past
    # the screen's top-left corner (the PS/2 mouse's steps, as
    # mesa-test.sh's). The pictures are taken over VNC, not with the
    # monitor's screendump: QEMU has no surface for screendump once the
    # scanout is a GL texture (vnc-grab.py says why). `grabber` below
    # takes each once its line is in the log, twice (the frame may
    # follow its line by a tick), during the pause that a held Shift
    # gives (harmless to glspin and the display).
    corner="!mouse_move,-120,-120 !mouse_move,-120,-120 !mouse_move,-120,-120 !mouse_move,-120,-120 !mouse_move,-120,-120"
    steps="$steps $(keys 'GALLIUM_DRIVER=softpipe glspin --still') ret next~~:[glspin],still:,g,goes,on $corner"
    steps="$steps !sendkey,shift,5000 alt-f4 next~~:[glspin],closed"
    steps="$steps $(keys 'glspin --still --mark-memory') ret next~~:[glspin],its,memory,marked"
    steps="$steps !sendkey,shift,5000 alt-f4 next~~:[glspin],closed"
    for how in 'GALLIUM_DRIVER=softpipe glspin --frames 200' 'TAAJ_GLWINDOW_READBACK=1 glspin --frames 200' 'glspin --frames 200'; do
        steps="$steps $(keys "$how") ret next~~:[glspin],200,frames alt-f4 next~~:[glspin],closed"
    done
fi
# The screen over VNC (k229-compose-1): egl-headless reads each flushed
# GL scanout back into the console's 2D surface, which VNC serves.
ROOT=$(cd "$(dirname "$0")/.." && pwd)
VNC=$LOG.vnc
rm -f "$LOG" "$VNC" "$LOG".soft*.ppm "$LOG".gpu*.ppm
grab() { # once a line matches PATTERN: the screen into OUT.ppm and OUTb.ppm
    tries=0
    while ! grep -aq "$1" "$LOG" 2>/dev/null; do
        tries=$((tries + 1))
        [ $tries -lt 9000 ] || return
        sleep 0.1
    done
    sleep 1.5
    python3 -I "$ROOT/tools/vnc-grab.py" "$VNC" "$2.ppm" > /dev/null
    sleep 0.5
    python3 -I "$ROOT/tools/vnc-grab.py" "$VNC" "$2b.ppm" > /dev/null
}
grabber=
if [ "${GLSPIN:-}" = yes ]; then
    ( grab '\[glspin\] still: g goes on' "$LOG.soft"; grab '\[glspin\] its memory marked' "$LOG.gpu" ) &
    grabber=$!
fi
env ${TAAJ_GPU_ENV:-} DISK="$DISK" SMP=2 KEYS="$steps" \
    QEMU_ARGS="$TAAJ_GPU_DEVICE $TAAJ_GPU_HEADLESS -vnc unix:$VNC" "$HERE/qemu-boot.sh" "$IMAGE" "$LOG" 480
[ -z "$grabber" ] || kill "$grabber" 2>/dev/null
rm -f "$VNC"

grep -aq "\[gpu\] the display's first flush shown" "$LOG" \
    || fail "the screen on the 3D device: the display's first flush was not shown" "$LOG"
grep -aq '\[gpu\] 3D: VIRGL taken' "$LOG" \
    || fail "the GPU's driver did not take VIRGL (is the device virtio-gpu-gl-pci?)" "$LOG"
grep -aEq '\[gpu\] 3D: capability set [12] \(VIRGL2?\), version [0-9]+, [0-9]+ bytes' "$LOG" \
    || fail "no capability set" "$LOG"
grep -aE '\[virglcheck\] (FAILED|no 3D)' "$LOG" && fail "virglcheck failed" "$LOG"
grep -aEq '\[virglcheck\] [0-9]+ checks passed' "$LOG" \
    || fail "virglcheck gave no verdict" "$LOG"
for context in 1 2; do
    grep -aEq "\\[gpu\\] 3D: context $context closed, [0-9]+ resources freed\$" "$LOG" \
        || fail "context $context was not closed and freed cleanly when virglcheck ended" "$LOG"
done
if [ "${GLSPIN:-}" = yes ]; then
    grep -aE '\[glspin\] (error: )?FAIL' "$LOG" && fail "glspin failed" "$LOG"
    grep -aE '"glspin" (ended by signal|exited with code [1-9])' "$LOG" && fail "glspin did not end well" "$LOG"
    [ "$(grep -ac '"glspin" exited with code 0' "$LOG")" = 7 ] || fail "glspin did not run seven times to the end" "$LOG"
    grep -aq '\[glspin\] headless renderer: softpipe' "$LOG" \
        || fail "GALLIUM_DRIVER=softpipe did not give softpipe" "$LOG"
    grep -aq '\[glspin\] headless renderer: virgl' "$LOG" \
        || fail "glspin did not draw with virgl (Mesa took softpipe: no gpu3d for it?)" "$LOG"
    compared=$(grep -aoE '\[glspin\] compared with /tmp/soft.ppm: [0-9]+ of [0-9]+ pixels differ, by at most [0-9]+; [0-9]+ of them on an edge, the rest by at most [0-9]+' "$LOG") \
        || fail "glspin did not compare its frame with softpipe's" "$LOG"
    # The same picture: the host's GPU rasterises and rounds by its own
    # rules (OpenGL allows both), so a pixel on an edge - the cube
    # against the background, one face against another - may be inside
    # for one and outside for the other, and differ by the whole step
    # (150 here), and a lit pixel may be one step apart. MaK-WSL's two
    # GPUs: Intel 269 pixels apart, 8 on edges; NVIDIA 4,329, 155 on
    # edges - the rest by 1 on both. So: off the edges by at most 8, and
    # at most 1% of the pixels (3,072) apart on edges.
    edges=$(echo "$compared" | sed -E 's/.*; ([0-9]+) of them on an edge.*/\1/')
    inside=$(echo "$compared" | sed -E 's/.*the rest by at most ([0-9]+)/\1/')
    [ "$inside" -le 8 ] || fail "virgl's frame differs from softpipe's off the edges by up to $inside" "$LOG"
    [ "$edges" -le 3072 ] || fail "virgl's frame differs from softpipe's in $edges pixels on edges (1% is 3072)" "$LOG"
    # k229-compose-1: the window composed on the GPU.
    grep -aEq '\[gpu\] 3D: context [0-9]+.s resource 0x[0-9a-f]+ \(640x480\) shared as [0-9]+' "$LOG" \
        || fail "glspin's texture was not shared" "$LOG"
    grep -aEq '\[gpu\] 3D: window [0-9]+ composed on the GPU from share [0-9]+' "$LOG" \
        || fail "the GPU's driver did not bind glspin's share to its window" "$LOG"
    grep -aEq '\[display\] window [0-9]+ composed on the GPU \(share [0-9]+, 640x480\)' "$LOG" \
        || fail "the display did not compose glspin's window on the GPU" "$LOG"
    grep -aq '\[glspin\] kept on the GPU' "$LOG" || fail "glspin was not told its frames are kept on the GPU" "$LOG"
    grep -aq 'blits were refused' "$LOG" && fail "the device refused the compositor's blits" "$LOG"
    # Ended: each GPU window's share out of the compositor's context and
    # the display told (glspin exits before its window is closed: Mesa
    # destroys the texture first, or the context's close takes it), and
    # its resource freed with its context.
    [ "$(grep -ac "share [0-9]* gone (.*): out of the compositor's context, the display told" "$LOG")" -ge 2 ] \
        || fail "a GPU window's share was not taken back when glspin ended" "$LOG"
    grep -aEq '\[gpu\] 3D: while window [0-9]+ was composed on the GPU: [1-9][0-9]* batches with blits' "$LOG" \
        || fail "no batch was composed on the GPU (no blits sent)" "$LOG"
    picked=
    for soft in "$LOG.soft.ppm" "$LOG.softb.ppm"; do
        for gpu in "$LOG.gpu.ppm" "$LOG.gpub.ppm"; do
            if [ -z "$picked" ] && python3 -I "$ROOT/ports/mesa/glspin-check.py" compare "$soft" "$gpu" 640x480 > "$LOG.check" 2>&1; then
                picked=yes
            fi
        done
    done
    [ -n "$picked" ] || fail "the GPU-composed window against softpipe's: $(cat "$LOG.check")" "$LOG"
    # Three runs of 200 frames in a window: softpipe, virgl copied back,
    # virgl kept on the GPU - each said so.
    for how in 'drawn on the CPU \(softpipe\)' 'virgl, copied back' 'virgl, kept on the GPU'; do
        grep -aEq "\[glspin\] 200 frames, 640x480: .*; $how" "$LOG" || fail "no 200 frames $how" "$LOG"
    done
fi
grep -a 'has not answered for' "$LOG" && fail "a service stopped answering" "$LOG"
grep -a 'a flush failed' "$LOG" && fail "a flush of the screen failed" "$LOG"

echo "  the host's GL: ${TAAJ_GPU_ENV:-as the render node has it}"
grep -aoE '\[gpu\] 3D: (VIRGL taken|capability set).*' "$LOG" | sed 's/^/    /'
grep -aoE '\[virglcheck\] .*' "$LOG" | sed 's/^/    /'
if [ "${GLSPIN:-}" = yes ]; then
    echo "  Mesa: softpipe and virgl, glspin's frame (640x480):"
    grep -aoE '\[glspin\] (headless|compared).*' "$LOG" | sed 's/^/    /'
    echo "  The screen composed on the GPU (k229-compose-1):"
    sed 's/^/    /' "$LOG.check"
    grep -aoE '\[glspin\] 200 frames.*' "$LOG" | sed 's/^/    /'
    grep -aoE '\[gpu\] 3D: while window .*' "$LOG" | sed 's/^/    /'
fi
echo "  the driver's refusals (each a check above):"
grep -aoE '\[gpu\] 3D: context [0-9]+.s [A-Za-z]+ refused: .*' "$LOG" | sed 's/^/    /'
exit 0
