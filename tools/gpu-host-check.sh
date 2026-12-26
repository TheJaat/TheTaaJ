#!/bin/sh
# gpu-host-check.sh - can this host give a guest virtio-gpu's 3D device,
# and whose OpenGL draws it? (K229, k229-virgl-1, step 0; `make
# gpu-host-check`.) No guest: QEMU is started paused (-S) with
# virtio-gpu-gl-pci and egl-headless, as the GPU boots start it, and the
# libraries it has loaded a few seconds later say which GL it took:
#   d3d12   WSL2's Mesa driver over Direct3D 12 - the Windows GPU, its
#           maker's driver loaded beside it (libd3d12.so, and NVIDIA's
#           libnvwgf2umx.so or Intel's or AMD's)
#   other   a real render node's driver (iris, radeonsi, ...)
#   llvmpipe  Mesa's CPU renderer: the render node belongs to no GPU
#           (vgem) and no other driver was asked for
# The Makefile passes what it worked out: TAAJ_GPU_NODE (the render
# node, empty if none can be opened), TAAJ_GPU_QEMU (yes if QEMU has
# the device) and TAAJ_GPU_ENV (GALLIUM_DRIVER=..., when asked for).
set -u
if [ -z "${TAAJ_GPU_QEMU:-}" ]; then
    echo "gpu-host-check: this QEMU has no virtio-gpu-gl-pci (built without virglrenderer or OpenGL)"
    exit 1
fi
if [ -z "${TAAJ_GPU_NODE:-}" ]; then
    echo "gpu-host-check: no render node this user can open (/dev/dri/renderD*): egl-headless needs one."
    echo "  On WSL2 there is none until vgem is loaded (sudo modprobe vgem); elsewhere, be in the render group."
    exit 1
fi
log=$(mktemp)
trap 'rm -f "$log"' EXIT
# shellcheck disable=SC2086 # TAAJ_GPU_ENV is words: NAME=VALUE ...
env ${TAAJ_GPU_ENV:-} qemu-system-x86_64 -machine q35 -m 128 -nodefaults -S -monitor none -serial none \
    -vga none -device virtio-gpu-gl-pci -display "egl-headless,rendernode=$TAAJ_GPU_NODE" > "$log" 2>&1 &
pid=$!
# QEMU makes its EGL context while it starts, before the guest runs: 3 s
# is ample, and it is still running then unless it failed.
sleep 3
if ! kill -0 "$pid" 2> /dev/null; then
    wait "$pid"
    echo "gpu-host-check: QEMU would not start with the 3D device:"
    sed 's/^/  /' "$log"
    exit 1
fi
maps=$(grep -o '/[^ ]*\.so[^ ]*' "/proc/$pid/maps" | sort -u)
kill "$pid"
wait "$pid" 2> /dev/null
echo "gpu-host-check: QEMU runs virtio-gpu-gl-pci with egl-headless on $TAAJ_GPU_NODE (${TAAJ_GPU_ENV:-no GL driver asked for})"
if echo "$maps" | grep -q 'libd3d12'; then
    vendor=$(echo "$maps" | grep '/usr/lib/wsl/drivers/' | sed 's|.*/||' | tr '\n' ' ')
    echo "gpu-host-check: its GL is d3d12, on the Windows GPU (the vendor's driver: ${vendor:-none seen})"
elif echo "$maps" | grep -q '_dri\.so\|libgallium'; then
    drivers=$(echo "$maps" | grep -o '[a-z0-9_]*_dri\.so' | tr '\n' ' ')
    if [ -n "$drivers" ]; then
        echo "gpu-host-check: its GL is Mesa's $drivers"
    else
        echo "gpu-host-check: its GL is Mesa's gallium with no GPU driver beside it: llvmpipe, on the CPU"
    fi
else
    echo "gpu-host-check: its GL is not Mesa's:"
    echo "$maps" | grep -i 'gl\|nvidia' | sed 's/^/  /'
fi
