#!/bin/sh
# linux-guest.sh - J115's Linux half: smallfiles.c as /init in a Linux
# guest, on the same QEMU machine and disk as TheTaaJ's half
# (smallfiles-test.sh): KVM where there is one, 512 MiB, one CPU, a raw
# disk of 256 MiB as virtio-blk-pci with cache=unsafe - here ext4 with
# 4 KiB blocks, there TaajFS.
#
#   usage: linux-guest.sh KERNEL MODULES_DIR WORK LOG
#     KERNEL       a bzImage (on WSL, the host's own: C:\Program Files\WSL\tools\kernel)
#     MODULES_DIR  that kernel's modules (/usr/lib/modules/`uname -r` on WSL):
#                  virtio_blk.ko is a module there
#     WORK         a directory for the disk, the program and the initramfs
#     LOG          the guest's console
set -eu
KERNEL=$1
MODULES=$2
WORK=$3
LOG=$4
HERE=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$WORK"
trap 'rm -f "$WORK/ext4.img"' EXIT
gcc -O2 -Wall -static -o "$WORK/init" "$HERE/smallfiles.c"
python3 -I "$HERE/cpio.py" "$WORK/initramfs.cpio" init="$WORK/init" \
    virtio_blk.ko="$(find "$MODULES" -name virtio_blk.ko 2>/dev/null | head -1)"
rm -f "$WORK/ext4.img"
truncate -s 256M "$WORK/ext4.img"
mkfs.ext4 -q -F -b 4096 "$WORK/ext4.img"
ACCEL=$([ -r /dev/kvm ] && [ -w /dev/kvm ] && echo kvm || echo tcg)
timeout 3600 qemu-system-x86_64 -accel "$ACCEL" -m 512M -smp 1 -display none -no-reboot \
    -kernel "$KERNEL" -initrd "$WORK/initramfs.cpio" \
    -append "console=ttyS0 rdinit=/init quiet panic=-1" -serial "file:$LOG" \
    -drive "file=$WORK/ext4.img,format=raw,if=none,cache=unsafe,id=disk0" -device virtio-blk-pci,drive=disk0
tr -d '\r' < "$LOG" > "$LOG.text"
grep -q "^smallfiles: done$" "$LOG.text" || { echo "linux-guest: the runs did not all finish (see $LOG)"; exit 1; }
grep "^smallfiles: small" "$LOG.text"
