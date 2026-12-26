#!/bin/sh
# llvmpipe-test.sh - Mesa's llvmpipe on TheTaaJ (K230, k230-llvmpipe-1):
# shaders compiled to machine code by LLVM while the program runs, behind
# the jit handle (jit-1), on the PC.
#
#   usage: llvmpipe-test.sh IMAGE DISK LOG OSMESA_TEST GLSPIN LLVMJIT VKSPIN
#
#   IMAGE        the ISO
#   DISK         the disk to make and boot with
#   OSMESA_TEST  osmesa-test, GLSPIN glspin, both built with llvmpipe
#                (make mesa64); LLVMJIT llvmjit (make llvmjit64); VKSPIN
#                vkspin, linked with lavapipe (make mesa64)
#
# The steps:
#
#   llvmjit      (`uses jit`) LLVM's MCJIT and ORC compile functions (one
#                calling the C library's sin by name) and
#                run them; W^X on that code: mprotect RWX, RW and R EACCES,
#                LLVM's own protectMappedMemory(RWX) an error, and the
#                kernel, past libc, refuses the code read-write with
#                every handle below 256 and every access past
#                read-execute; a symbol defined nowhere named by MCJIT's
#                error and ORC's - "llvmjit: N checks, all passed"
#   osmesa-test  (no manifest: no jit handle) Mesa says so - "gallivm: no
#                jit handle ..." - and draws with softpipe: the
#                renderer softpipe, its triangle the host's to the bit
#   glspin --still --frames N --driver softpipe
#                softpipe's first frame, the host's (mesa-test.sh's
#                hash), a picture taken; g: N frames timed; Alt+F4
#   glspin --still --frames N
#                (`uses jit`) the default driver: llvmpipe ("renderer:
#                llvmpipe (LLVM 23.1.5, ...)"), its first frame a picture
#                taken and compared with softpipe's - the same cube, not
#                the same bits (glspin-check.py near) - and its own hash
#                the same in every boot (LLVMPIPE_HASH); g: N frames
#                timed; Alt+F4
#   vkspin --still --frames N
#                (`uses jit`) the cube through Vulkan on lavapipe ("[vkspin]
#                llvmpipe (LLVM 23.1.5, ...), Vulkan 1.4..."), its first
#                frame a picture taken and compared with glspin's on
#                llvmpipe (near: the same cube and light, another
#                pipeline); g: N frames timed; Alt+F4
#   echo done
#
# Then the drivers' frame times, and llvmpipe's speed-up over softpipe,
# are said.

set -u
IMAGE=$1
DISK=$2
LOG=$3
OSMESA_TEST=$4
GLSPIN=$5
LLVMJIT=$6
VKSPIN=$7
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
HERE=$ROOT/kernel/kernel64/scripts
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
# mesa-test.sh's: osmesa-test's triangle and glspin's first frame on
# softpipe, the host's (make mesa-host).
HASH=a8574d7c2aa91e15
SOFTPIPE_HASH=9cced2df7a55f9e8
# llvmpipe's first frame, as OSMesa writes it: TheTaaJ's own (there is no
# host llvmpipe built from the same Mesa and LLVM to give it: Not done in
# the journal), the same in every boot - on QEMU's own CPU model (qemu64:
# SSE3, no SSE4.1, F16C, FMA or AVX), whose SSE makes llvmpipe's vectors
# 128 bits. The code llvmpipe makes follows the CPU's features (SSE4.1's
# rounding, FMA's fused products, AVX's 256 bits), and so may the bits:
# with another CPU model (TAAJ_CPU set) the hash is only said.
LLVMPIPE_HASH=6b53735a66239ed1
VKSPIN_HASH=09b4196535156c61
LLVMPIPE_BITS=128
FRAMES=200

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

for program in "$OSMESA_TEST" "$GLSPIN" "$LLVMJIT" "$VKSPIN"; do
    [ -f "$program" ] || fail "no $program: make mesa64 llvmjit64 first"
done
rm -f "$DISK" "$LOG".*.ppm
# 256 MiB: with LLVM in them, glspin, osmesa-test and vkspin are some 50
# MB each, llvmjit 28.
"$TFSTOOL" mkfs "$DISK" 65536 > /dev/null && truncate -s 256M "$DISK" || fail "cannot make the disk"
"$TFSTOOL" put "$DISK" osmesa-test "$OSMESA_TEST" > /dev/null || fail "cannot put osmesa-test on the disk"
"$TFSTOOL" put "$DISK" glspin "$GLSPIN" > /dev/null || fail "cannot put glspin on the disk"
"$TFSTOOL" put "$DISK" llvmjit "$LLVMJIT" > /dev/null || fail "cannot put llvmjit on the disk"
"$TFSTOOL" put "$DISK" vkspin "$VKSPIN" > /dev/null || fail "cannot put vkspin on the disk"

# The pointer off the window, to the screen's top-left corner, before
# each picture (mesa-test.sh's way).
away="!mouse_move,-120,-120 !mouse_move,-120,-120 !mouse_move,-120,-120 !mouse_move,-120,-120 !mouse_move,-120,-120"
# The second glspin says what the first did: its waits are next~~:,
# which look only after the last key.
steps="$(keys 'llvmjit') ret ~~"
steps="$steps $(keys 'osmesa-test') ret ~~"
steps="$steps $(keys "glspin --still --frames $FRAMES --driver softpipe") ret see~~:[glspin],still:,g,goes,on"
steps="$steps $away !screendump,$LOG.soft.ppm !screendump,$LOG.softb.ppm"
steps="$steps $(keys 'g') see~~:[glspin],$FRAMES,frames alt-f4 see~~:[glspin],closed"
steps="$steps $(keys "glspin --still --frames $FRAMES") ret next~~:[glspin],still:,g,goes,on"
steps="$steps $away !screendump,$LOG.llvm.ppm !screendump,$LOG.llvmb.ppm"
steps="$steps $(keys 'g') next~~:[glspin],$FRAMES,frames alt-f4 next~~:[glspin],closed"
steps="$steps $(keys "vkspin --still --frames $FRAMES") ret see~~:[vkspin],still:,g,goes,on"
steps="$steps $away !screendump,$LOG.vk.ppm !screendump,$LOG.vkb.ppm"
steps="$steps $(keys 'g') see~~:[vkspin],$FRAMES,frames alt-f4 see~~:[vkspin],closed"
steps="$steps $(keys 'echo done') ret ~"

echo "Booting to draw with llvmpipe (log: $LOG)..."
DISK="$DISK" SMP=2 KEYS="$steps" "$HERE/qemu-boot.sh" "$IMAGE" "$LOG" 240

# llvmjit: LLVM's JIT alone, and W^X on its code.
said '\[shell\] line: "llvmjit"' "the keys did not reach the shell"
grep -a 'llvmjit: WRONG' "$LOG" && fail "llvmjit failed a check"
said 'llvmjit: MCJIT \(SectionMemoryManager\): f\(6, 7\) = 49, sum\(100\) = 5050' "MCJIT's code did not run"
said 'llvmjit: MCJIT: g\(0\.5\) = 2 sin\(0\.5\) = 0\.958851' "MCJIT's code did not call the C library's sin"
said 'llvmjit: ORC \(LLJIT, RTDyld\): f\(6, 7\) = 49, g\(0\.5\) = 0\.958851' "ORC's code did not run"
said 'llvmjit: W\^X: mprotect RWX, RW and R of the code EACCES' "W^X on LLVM's code was not checked"
said 'llvmjit: W\^X: the kernel refused the code read-write with every handle below 256 \(0 accepted\), and accesses 4-15 \(0 accepted\)' \
    "the kernel did not refuse LLVM's code made writable"
said 'llvmjit: MCJIT runtime functions: half floats exact \(to_half\(0\.1\) = 0x2e66, from_half\(0x0001\) = 0x1(\.0*)?p-24\), powi\(1\.5, 3\) = 3\.375, 2\^64 / 3 = 0x5555555555555555' \
    "MCJIT's code did not call the compiler's runtime functions (half floats, powi, 128-bit division) right"
said 'llvmjit: ORC: a symbol defined nowhere refused: .*taaj_defined_nowhere' "ORC did not refuse a missing symbol by name"
said 'llvmjit: MCJIT: a symbol defined nowhere: the engine.s error names it: .*taaj_defined_nowhere' \
    "MCJIT did not say a symbol defined nowhere by name"
said 'llvmjit: [0-9]+ checks, all passed' "llvmjit did not pass"
said '"llvmjit" exited with code 0' "llvmjit did not exit with 0"

# osmesa-test: no jit handle - told, and softpipe.
grep -aE '"osmesa-test" (ended by signal|exited with code [1-9])' "$LOG" && fail "osmesa-test did not end well"
said 'gallivm: no jit handle \(the program.s manifest does not say `uses jit`\)' \
    "Mesa did not say osmesa-test has no jit handle"
said '\[osmesa-test\] softpipe, 3\.3 \(Compatibility Profile\) Mesa 25\.0\.7: 64x64' \
    "osmesa-test, with no jit handle, did not draw with softpipe"
said "\\[osmesa-test\\] .* hash $HASH" "osmesa-test's picture (softpipe) is not the host's ($HASH)"
said '"osmesa-test" exited with code 0' "osmesa-test did not exit with 0"

# glspin, twice.
grep -aE '\[glspin\] (error: )?FAIL' "$LOG" && fail "glspin failed"
grep -aE '"glspin" (ended by signal|exited with code [1-9])' "$LOG" && fail "glspin did not end well"
[ "$(grep -ac '"glspin" exited with code 0' "$LOG")" = 2 ] || fail "glspin did not run and exit with 0 twice"
said '\[glspin\] renderer: softpipe' "glspin --driver softpipe did not draw with softpipe"
said "\\[glspin\\] window 640x480, .*: first frame hash $SOFTPIPE_HASH" \
    "softpipe's first frame is not the host's (hash $SOFTPIPE_HASH)"
said '\[glspin\] renderer: llvmpipe \(LLVM 23\.1\.5, [0-9]+ bits\)' "glspin did not draw with llvmpipe by default"
grep -a 'gallivm: no jit handle' "$LOG" | grep -aq glspin && fail "glspin was told it has no jit handle"
llvm_hash=$(grep -aoE '\[glspin\] window 640x480, [^:]*: first frame hash [0-9a-f]+' "$LOG" | sed -n '2s/.* //p')
[ -n "$llvm_hash" ] || fail "llvmpipe's first frame said no hash"
[ "$llvm_hash" != "$SOFTPIPE_HASH" ] || fail "llvmpipe's first frame is softpipe's to the bit (was llvmpipe drawing?)"
if [ -n "${TAAJ_CPU:-}" ]; then
    echo "llvmpipe's first frame hash $llvm_hash not checked: TAAJ_CPU=$TAAJ_CPU (pinned for QEMU's own model)"
else
    said "\\[glspin\\] renderer: llvmpipe \\(LLVM 23\\.1\\.5, $LLVMPIPE_BITS bits\\)" \
        "llvmpipe's vectors are not $LLVMPIPE_BITS bits on QEMU's own CPU model"
    [ "$llvm_hash" = "$LLVMPIPE_HASH" ] \
        || fail "llvmpipe's first frame hash is $llvm_hash, not $LLVMPIPE_HASH (QEMU's own CPU model's, every boot)"
fi
# The two first frames on the screen: the same cube. llvmpipe's shading
# differs from softpipe's by its arithmetic (vectors of floats,
# fixed-point colour): about 3% of the box's pixels differ, nearly all by
# a few levels (the first boots: 9725 pixels, 1 by more than 16). So: at
# most 100 pixels more than 16 levels apart in a colour.
check=
for soft in "$LOG.soft.ppm" "$LOG.softb.ppm"; do
    for llvm in "$LOG.llvm.ppm" "$LOG.llvmb.ppm"; do
        if python3 -I "$ROOT/ports/mesa/glspin-check.py" near "$soft" "$llvm" 640x480 16 100 > "$LOG.check" 2>&1; then
            check=yes
            break 2
        fi
    done
done
[ -n "$check" ] || fail "llvmpipe's first frame on the screen is not softpipe's cube: $(cat "$LOG.check")"
near=$(cat "$LOG.check")

# vkspin: Vulkan on lavapipe.
grep -aE '\[vkspin\] (error: )?FAIL' "$LOG" && fail "vkspin failed"
grep -aE '"vkspin" (ended by signal|exited with code [1-9])' "$LOG" && fail "vkspin did not end well"
said '\[vkspin\] llvmpipe \(LLVM 23\.1\.5, [0-9]+ bits\), Vulkan 1\.' "vkspin did not find lavapipe's device"
said '\[vkspin\] window 640x480: first frame hash [0-9a-f]+' "vkspin's first frame said no hash"
vk_hash=$(grep -aoE '\[vkspin\] window 640x480: first frame hash [0-9a-f]+' "$LOG" | head -1 | sed 's/.* //')
# vkspin's first frame is made to be the same on every machine (its
# header): TheTaaJ's lavapipe draws the bits Linux's does (k230-vulkan-1,
# Ubuntu's Mesa 26.0.8 and LLVM 21: VKSPIN_HASH).
[ "$vk_hash" = "$VKSPIN_HASH" ] || fail "vkspin's first frame hash is $vk_hash, not $VKSPIN_HASH (Linux's lavapipe's)"
# And on the screen it is glspin's cube, at its place, but lit by
# vkspin's own shader (no GL fixed-function lighting): the first boots,
# 63337 pixels apart by 46 levels at most. So: at most 100 pixels more
# than 64 levels apart, which a cube out of place would pass by far.
check=
for vk in "$LOG.vk.ppm" "$LOG.vkb.ppm"; do
    for llvm in "$LOG.llvm.ppm" "$LOG.llvmb.ppm"; do
        if python3 -I "$ROOT/ports/mesa/glspin-check.py" near "$llvm" "$vk" 640x480 64 100 > "$LOG.check" 2>&1; then
            check=yes
            break 2
        fi
    done
done
[ -n "$check" ] || fail "vkspin's first frame on the screen is not glspin's cube: $(cat "$LOG.check")"
vk_near=$(cat "$LOG.check")
said '\[vkspin\] closed' "vkspin did not close its window (Alt+F4)"
said '"vkspin" exited with code 0' "vkspin did not exit with 0"
said '\[shell\] line: "echo done"' "the shell did not get its keys back after glspin"
grep -a 'has not answered for' "$LOG" && fail "a service stopped answering during the test"

# The two drivers' frames: the speed-up.
soft_us=$(grep -aoE "\\[glspin\\] $FRAMES frames, 640x480: [0-9]+ us a frame drawn" "$LOG" | sed -n '1s/.*: \([0-9]*\) us.*/\1/p')
llvm_us=$(grep -aoE "\\[glspin\\] $FRAMES frames, 640x480: [0-9]+ us a frame drawn" "$LOG" | sed -n '2s/.*: \([0-9]*\) us.*/\1/p')
[ -n "$soft_us" ] && [ -n "$llvm_us" ] || fail "glspin did not time $FRAMES frames with each driver"
vk_us=$(grep -aoE "\\[vkspin\\] $FRAMES frames, 640x480: [0-9]+ us a frame drawn" "$LOG" | sed -n '1s/.*: \([0-9]*\) us.*/\1/p')
[ -n "$vk_us" ] || fail "vkspin did not time $FRAMES frames"
first_soft=$(grep -aoE '\[glspin\] window 640x480, .*first frame [0-9]+ us' "$LOG" | sed -n '1s/.*first frame \([0-9]*\) us/\1/p')
first_llvm=$(grep -aoE '\[glspin\] window 640x480, .*first frame [0-9]+ us' "$LOG" | sed -n '2s/.*first frame \([0-9]*\) us/\1/p')
echo "llvmjit: $(grep -aoE 'llvmjit: [0-9]+ checks, all passed' "$LOG" | head -1 | sed 's/llvmjit: //')"
echo "osmesa-test, no jit handle: told, and softpipe's triangle (hash $HASH)"
echo "llvmpipe's first frame: hash $llvm_hash; against softpipe's: $near"
echo "glspin, 640x480, $FRAMES frames: softpipe $soft_us us a frame, llvmpipe $llvm_us us a frame ($(awk "BEGIN { printf \"%.1f\", $soft_us / ($llvm_us > 0 ? $llvm_us : 1) }")x); first frame (compiling its shaders) softpipe $first_soft us, llvmpipe $first_llvm us"
echo "vkspin on lavapipe: first frame hash $vk_hash; against glspin's on llvmpipe: $vk_near; $vk_us us a frame"
exit 0
