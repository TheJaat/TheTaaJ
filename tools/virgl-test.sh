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
#   (k229-blend-2, windows' memory as the GPU's textures; GLSPIN=yes)
#   display bench textures off, then source /tex.taaj
#                  windows composed on the CPU: glspin drawn by softpipe
#                  in a window, the search window (247 of 255 opaque)
#                  over it - the screen taken; then, from the script,
#                  `display bench textures on`: every window's memory
#                  kept as a texture of the GPU driver's, drawn by the
#                  GPU (the search window laid over glspin's with
#                  blending) - the screen taken again: the two the same
#                  (texture-check.py: every opaque pixel exactly, the
#                  translucent window's to 2 a channel)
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
#   (k229-blend-1, what lies over a GPU window drawn on the GPU)
#   the same window, the pointer moved over it: the screen taken -
#                  the cursor plane draws the arrow, the window stays
#                  the GPU's (compared again, no magenta)
#   source /blend.taaj
#                  the same window again (in the background), a
#                  headless softpipe run of about a second, and a small
#                  softpipe glspin (240x160) opened over the first: its shadow falls on the GPU
#                  window, and must be on the screen as the CPU draws
#                  one (glspin-check.py shadow); no magenta
#   glspin --frames 100000, then Ctrl+Alt+L
#                  a GPU window drawing frames, and the system's own
#                  screen (the lock's) put up over it: not one pixel of
#                  glspin may be on the screen (glspin-check.py
#                  covered), twice; Escape twice, the window closed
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
steps=
if [ "${GLSPIN:-}" = yes ]; then
    # k229-blend-2: first, while the terminal has only a line or two -
    # its top lines are compared too. The script holds the shell while
    # the pictures are taken (6 s each, `forever for 600`), then both
    # windows are closed, the search's first (it has the focus).
    steps="$(keys 'display bench textures off') ret next~~:no,longer,kept,as"
    steps="$steps $(keys 'source /tex.taaj') ret next~~:memory,kept,as,the next~~:forever:,spin,for,600"
    steps="$steps !sendkey,audiostop,7000 alt-f4 next~~:[search],closed alt-f4 next~~:[glspin],closed"
fi
steps="$steps $(keys 'virglcheck') ret ~~"
if [ "${GLSPIN:-}" = yes ]; then
    steps="$steps $(keys 'GALLIUM_DRIVER=softpipe glspin --headless --frames 200 /tmp/soft.ppm') ret ~~"
    steps="$steps $(keys 'glspin --headless --frames 200 --compare /tmp/soft.ppm') ret ~~"
    # k229-compose-1: in a window. The pointer moved off it first, past
    # the screen's top-left corner (the PS/2 mouse's steps, as
    # mesa-test.sh's). The pictures are taken over VNC, not with the
    # monitor's screendump: QEMU has no surface for screendump once the
    # scanout is a GL texture (vnc-grab.py says why). `grabber` below
    # takes each once its line is in the log, twice (the frame may
    # follow its line by a tick), during the pause that a held key
    # gives. The key is Stop (a media key: the keyboard's decoder drops
    # it, `input::Decoder::feed`), not Shift (k229-blend-1, Bugs 4):
    # QEMU's sendkey queues the key's up AND a wait as long as the hold
    # after it, so a second hold sent within twice the first's time is
    # pressed late, while the next line is typed - a held Shift typed
    # "source /BLEND>TAAJ". A late Stop types nothing.
    corner="!mouse_move,-120,-120 !mouse_move,-120,-120 !mouse_move,-120,-120 !mouse_move,-120,-120 !mouse_move,-120,-120"
    steps="$steps $(keys 'GALLIUM_DRIVER=softpipe glspin --still') ret next~~:[glspin],still:,g,goes,on $corner"
    steps="$steps !sendkey,audiostop,5000 alt-f4 next~~:[glspin],closed"
    steps="$steps $(keys 'glspin --still --mark-memory') ret next~~:[glspin],its,memory,marked"
    # k229-blend-1: then the pointer over the window (from the corner,
    # into the window's middle), held still while the grabber takes the
    # screen again (`grabber` times it from the line above), and back.
    over="!mouse_move,100,100 !mouse_move,100,100 !mouse_move,100,100"
    steps="$steps !sendkey,audiostop,5000 $over !sendkey,audiostop,4000 $corner alt-f4 next~~:[glspin],closed"
    # A smaller window over a GPU one, both started by a script (the
    # shell runs its lines with no window taking the keys between): its
    # shadow over the GPU's picture. Then both closed, the top first.
    steps="$steps $(keys 'source /blend.taaj') ret next~~:[glspin],window,240x160"
    steps="$steps !sendkey,audiostop,5000 alt-f4 next~~:[glspin],closed alt-f4 next~~:[glspin],closed"
    # The system's screen (Ctrl+Alt+L: no passphrase chosen, so it asks
    # for one - the lock's screen) over a GPU window drawing frames.
    steps="$steps $(keys 'glspin --frames 100000') ret next~~:[glspin],kept,on,the,GPU ctrl-alt-l next~~:choose,a,passphrase"
    steps="$steps !sendkey,audiostop,5000 esc esc next~~:back,to,the,windows alt-f4 next~~:[glspin],closed"
    for how in 'GALLIUM_DRIVER=softpipe glspin --frames 200' 'TAAJ_GLWINDOW_READBACK=1 glspin --frames 200' 'glspin --frames 200'; do
        steps="$steps $(keys "$how") ret next~~:[glspin],200,frames alt-f4 next~~:[glspin],closed"
    done
fi
# The screen over VNC (k229-compose-1): egl-headless reads each flushed
# GL scanout back into the console's 2D surface, which VNC serves.
ROOT=$(cd "$(dirname "$0")/.." && pwd)
VNC=$LOG.vnc
rm -f "$LOG" "$VNC" "$LOG".soft*.ppm "$LOG".gpu*.ppm "$LOG".cursor*.ppm "$LOG".shadow*.ppm "$LOG".lock*.ppm "$LOG".tex*.ppm
grab() { # once COUNT lines (1) match PATTERN, AFTER seconds on (1.5): the screen into OUT.ppm and OUTb.ppm
    tries=0
    while [ "$(grep -ac "$1" "$LOG" 2>/dev/null || :)" -lt "${4:-1}" ] 2>/dev/null || [ ! -s "$LOG" ]; do
        tries=$((tries + 1))
        [ $tries -lt 9000 ] || return
        sleep 0.1
    done
    sleep "${3:-1.5}"
    python3 -I "$ROOT/tools/vnc-grab.py" "$VNC" "$2.ppm" > /dev/null
    sleep 0.5
    python3 -I "$ROOT/tools/vnc-grab.py" "$VNC" "$2b.ppm" > /dev/null
}
grabber=
if [ "${GLSPIN:-}" = yes ]; then
    # The pointer's (k229-blend-1): the first Shift is held 5 s from
    # the line, the moves, then the second 4 s - the two grabs above
    # end about 2 s after the line, so 4 s more is in the second hold.
    # (softpipe's window is glspin's second "still" - the first is
    # k229-blend-2's, under the search window.)
    ( grab '"search" opened' "$LOG.texoff" 2; grab "windows' memory kept as the GPU's textures" "$LOG.texon" 2.5
      grab '\[glspin\] still: g goes on' "$LOG.soft" 1.5 2; grab '\[glspin\] its memory marked' "$LOG.gpu"
      grab '\[glspin\] its memory marked' "$LOG.cursor" 4
      grab '\[glspin\] window 240x160' "$LOG.shadow"
      grab "the system's screen: choose a passphrase" "$LOG.lock" ) &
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
# virglcheck's two contexts: the first two made for a program (the
# compositor's context may be made before them, for the terminal's
# memory as a texture - k229-blend-2 - so they need not be 1 and 2).
# Their numbers taken after "context": the lines' "3D" is a number too,
# and was taken as a context 3 that only a third program's context
# (glspin's, when Mesa is built) made true (look-1, found in a tree
# without Mesa: "context 3 was not closed", with 1 and 2 closed).
for context in $(grep -aoE '\[gpu\] 3D: context [0-9]+ made for a program' "$LOG" | head -2 | grep -oE 'context [0-9]+' | grep -oE '[0-9]+'); do
    grep -aEq "\\[gpu\\] 3D: context $context closed, [0-9]+ resources freed\$" "$LOG" \
        || fail "context $context was not closed and freed cleanly when virglcheck ended" "$LOG"
done
[ "$(grep -acE '\[gpu\] 3D: context [0-9]+ made for a program' "$LOG")" -ge 2 ] || fail "virglcheck made no two contexts" "$LOG"
if [ "${GLSPIN:-}" = yes ]; then
    grep -aE '\[glspin\] (error: )?FAIL' "$LOG" && fail "glspin failed" "$LOG"
    grep -aE '"glspin" (ended by signal|exited with code [1-9])' "$LOG" && fail "glspin did not end well" "$LOG"
    [ "$(grep -ac '"glspin" exited with code 0' "$LOG")" = 12 ] || fail "glspin did not run twelve times to the end" "$LOG"
    # k229-blend-2: windows' memory as textures - each window kept, drawn
    # by the GPU as the CPU draws it (glspin's and the search window's
    # places from their lines; the terminal's top two lines too).
    grep -aEq "\[gpu\] 3D: window [0-9]+'s memory kept as a texture \([0-9]+x[0-9]+, resource 0x[0-9a-f]+\)" "$LOG" \
        || fail "no window's memory was kept as a texture" "$LOG"
    grep -aEq '\[display\] window [0-9]+: its memory kept as the GPU.s texture' "$LOG" || fail "the display composed no window from its memory's texture" "$LOG"
    grep -aq "not kept as the GPU's texture" "$LOG" && fail "a window's memory was refused as a texture" "$LOG"
    grep -aq 'uploads of a batch dropped' "$LOG" && fail "uploads were dropped" "$LOG"
    place() { # the frame's corner of the first window named $1, "X Y"
        grep -aoE "\\[display\\] window [0-9]+ \"$1\" opened, [0-9]+x[0-9]+ at \\([0-9]+, [0-9]+\\)" "$LOG" | head -1 | sed -E 's/.*at \(([0-9]+), ([0-9]+)\)/\1 \2/'
    }
    set -- $(place glspin) $(place search)
    [ $# = 4 ] || fail "glspin's and the search window's places are not in the log" "$LOG"
    area="$1,$2,650,512"; see_through="$3,$(($4 + 20)),562,384"
    python3 -I "$ROOT/tools/texture-check.py" "$LOG.texoff.ppm" "$LOG.texon.ppm" "$area" "$see_through" "22,104,1236,36" > "$LOG.check-tex" 2>&1 \
        || fail "windows' memory drawn by the GPU: $(cat "$LOG.check-tex")" "$LOG"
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
    # k229-blend-1: the pointer over it changed nothing (the cursor
    # plane: no arrow drawn into the screen, no memory shown).
    grep -aq 'the arrow drawn into the screen' "$LOG" && fail "the display drew the arrow into the screen (no cursor plane)" "$LOG"
    picked=
    for soft in "$LOG.soft.ppm" "$LOG.softb.ppm"; do
        for cursor in "$LOG.cursor.ppm" "$LOG.cursorb.ppm"; do
            if [ -z "$picked" ] && python3 -I "$ROOT/ports/mesa/glspin-check.py" compare "$soft" "$cursor" 640x480 > "$LOG.check-cursor" 2>&1; then
                picked=yes
            fi
        done
    done
    [ -n "$picked" ] || fail "the GPU window with the pointer over it: $(cat "$LOG.check-cursor")" "$LOG"
    # A smaller window's shadow over it, drawn by the GPU as the CPU
    # draws one; the GPU's pipeline for that made.
    grep -aq "\[gpu\] 3D: the compositor's vertex buffer made" "$LOG" || fail "the driver made no vertex buffer for the shades" "$LOG"
    grep -aE 'shades of a batch dropped|shades over GPU windows in one frame' "$LOG" && fail "shades were left out" "$LOG"
    picked=
    for shadow in "$LOG.shadow.ppm" "$LOG.shadowb.ppm"; do
        if [ -z "$picked" ] && python3 -I "$ROOT/ports/mesa/glspin-check.py" shadow "$LOG.soft.ppm" "$shadow" > "$LOG.check-shadow" 2>&1; then
            picked=yes
        fi
    done
    [ -n "$picked" ] || fail "the shadow over the GPU window: $(cat "$LOG.check-shadow")" "$LOG"
    # The system's screen over a GPU window drawing frames: both
    # pictures, every pixel.
    for lock in "$LOG.lock.ppm" "$LOG.lockb.ppm"; do
        python3 -I "$ROOT/ports/mesa/glspin-check.py" covered "$lock" > "$LOG.check-lock" 2>&1 \
            || fail "the system's screen over a GPU window: $(cat "$LOG.check-lock")" "$LOG"
    done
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
    echo "  Windows' memory as the GPU's textures (k229-blend-2):"
    sed 's/^/    /' "$LOG.check-tex"
    grep -aoE "\[gpu\] 3D: window [0-9]+'s (memory kept as a texture|texture let go).*" "$LOG" | sort -u | head -6 | sed 's/^/    /'
    echo "  The screen composed on the GPU (k229-compose-1):"
    sed 's/^/    /' "$LOG.check"
    echo "  Over the GPU window, on the GPU (k229-blend-1):"
    sed 's/^/    the pointer over it: /' "$LOG.check-cursor"
    sed 's/^/    /' "$LOG.check-shadow" "$LOG.check-lock"
    grep -aoE '\[glspin\] 200 frames.*' "$LOG" | sed 's/^/    /'
    grep -aoE '\[gpu\] 3D: while window .*' "$LOG" | sed 's/^/    /'
fi
echo "  the driver's refusals (each a check above):"
grep -aoE '\[gpu\] 3D: context [0-9]+.s [A-Za-z]+ refused: .*' "$LOG" | sed 's/^/    /'
exit 0
