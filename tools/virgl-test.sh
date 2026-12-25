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
fi
env ${TAAJ_GPU_ENV:-} DISK="$DISK" SMP=2 KEYS="$steps" \
    QEMU_ARGS="$TAAJ_GPU_DEVICE $TAAJ_GPU_HEADLESS" "$HERE/qemu-boot.sh" "$IMAGE" "$LOG" 240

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
    [ "$(grep -ac '"glspin" exited with code 0' "$LOG")" = 2 ] || fail "glspin did not run twice to the end" "$LOG"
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
fi
grep -a 'has not answered for' "$LOG" && fail "a service stopped answering" "$LOG"
grep -a 'a flush failed' "$LOG" && fail "a flush of the screen failed" "$LOG"

echo "  the host's GL: ${TAAJ_GPU_ENV:-as the render node has it}"
grep -aoE '\[gpu\] 3D: (VIRGL taken|capability set).*' "$LOG" | sed 's/^/    /'
grep -aoE '\[virglcheck\] .*' "$LOG" | sed 's/^/    /'
if [ "${GLSPIN:-}" = yes ]; then
    echo "  Mesa: softpipe and virgl, glspin's frame (640x480):"
    grep -aoE '\[glspin\] (headless|compared).*' "$LOG" | sed 's/^/    /'
fi
echo "  the driver's refusals (each a check above):"
grep -aoE '\[gpu\] 3D: context [0-9]+.s [A-Za-z]+ refused: .*' "$LOG" | sed 's/^/    /'
exit 0
