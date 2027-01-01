#!/bin/sh
# aarch64-as-qemu-boot.sh - qemu-boot.sh's interface, AArch64's boot
# (K168, for tools/on-aarch64.sh): a PC test's boot step run on the virt
# machine by aarch64-boot.sh.
#
#   usage: aarch64-as-qemu-boot.sh IMAGE LOG [SECONDS]
#
# Taken from qemu-boot.sh's environment: DISK (the system's disk, on
# virtio-mmio as AArch64's other tests put it), SMP (CPUs; also the host
# CPUs the machine may keep busy, aarch64-boot.sh's SLOTS), KEYS (the
# same names: aarch64-boot.sh types them at the serial port, "/", "~",
# "~~", "see:" and "next:" meaning what they mean there), MEMORY and
# QEMU_ARGS (passed on: only options the virt machine takes, a bare
# "-machine q35" dropped - see below). A "!" or "ask:" step is the PC's
# monitor and refused here.

set -eu
[ $# -ge 2 ] || { echo "usage: aarch64-as-qemu-boot.sh IMAGE LOG [SECONDS]" >&2; exit 2; }
HERE=$(cd "$(dirname "$0")" && pwd)
for key in ${KEYS:-}; do
    case $key in
        '!'*|ask:*) echo "aarch64-as-qemu-boot.sh: \"$key\" is a PC monitor command" >&2; exit 2 ;;
    esac
done
# "-machine q35" (or "-M q35"), with nothing after the name: the PC's
# PCI Express machine, which on AArch64 is the virt machine itself - the
# words are dropped (k168-5: init-hang-test asks for a q35 and is not
# about it). A q35 with options, or the PC's firmware (-bios), is the
# PC's own and refused.
case " ${QEMU_ARGS:-} " in
    *" q35,"*|*" -bios "*) echo "aarch64-as-qemu-boot.sh: \"${QEMU_ARGS:-}\" asks for the PC's machine or firmware" >&2; exit 2 ;;
esac
QEMU_ARGS=$(printf '%s' "${QEMU_ARGS:-}" | awk '{ out = ""; for (i = 1; i <= NF; i++) { if (($i == "-machine" || $i == "-M") && $(i + 1) == "q35") { i++; continue } out = out (out == "" ? "" : " ") $i } print out }')
SMP=${SMP:-1}
ARGS="-smp $SMP"
if [ -n "${DISK:-}" ]; then
    ARGS="$ARGS -drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0"
fi
QEMU_ARGS="$ARGS ${QEMU_ARGS:-}" SLOTS=${SLOTS:-$SMP} KEYS=${KEYS:-} \
    exec "$HERE/aarch64-boot.sh" "$@"
