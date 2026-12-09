#!/bin/sh
# mnt-exfat-test.sh - /mnt on exFAT (TheTaaJ J119): an exFAT volume made
# on this host, on a second disk, read by the machine's programs - and
# not written: every change is refused, and the disk is byte for byte
# as it was made. The step after kernel64/scripts/mnt-test.sh's FAT
# boots, in mnt64-test and aarch64-mnt-test.
#
#   usage: mnt-exfat-test.sh ARCH IMAGE DISK LOG EXFATMAKE SCRIPTS
#
# ARCH, IMAGE, DISK and LOG as mnt-test.sh's; EXFATMAKE the fat crate's
# examples/exfatmake (the volume is made by the crate's own builder, so
# nothing from exfatprogs is needed - though with fsck.exfat on the PATH
# the volume is held to it first); SCRIPTS kernel64/scripts, for
# qemu-boot.sh and aarch64-boot.sh.
#
# Two boots, the system disk as for every test and a second disk:
#
#   1. a disk that is one exFAT volume throughout (as a stick is made),
#      on virtio;
#   2. a disk with an MBR and an exFAT partition (type 0x07) at 1 MiB,
#      on NVMe (on AArch64, virtio over PCIe, as mnt-test.sh's).
#
# Typed at the machine's shell, each time:
#
#   ls /mnt                              what exfatmake put there
#   cat /mnt/hello.txt                   read
#   cat /mnt/alongername.text            a long name
#   cat /mnt/dir/note.txt                in a subdirectory
#   wc /mnt/big.txt                      78000 bytes, its clusters apart
#   wc /mnt/straight.txt                 the same, with no table chain
#   write /mnt/made.txt by taaj          refused: read-only
#   mkdir /mnt/made                      refused
#   rm /mnt/hello.txt                    refused
#   ls /mnt/dir

set -u
ARCH=$1
IMAGE=$2
DISK=$3
LOG=$4
EXFATMAKE=$5
HERE=$6

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

keys() {
    echo "$1" | sed -e 's/ /_/g' -e 's/./& /g' -e 's/_/spc/g' -e 's/\./dot/g' -e 's/\//slash/g'
}

KEYS="$(keys 'ls /mnt') ret ~ $(keys 'cat /mnt/hello.txt') ret ~ $(keys 'cat /mnt/alongername.text') ret ~ \
$(keys 'cat /mnt/dir/note.txt') ret ~ $(keys 'wc /mnt/big.txt') ret ~ $(keys 'wc /mnt/straight.txt') ret ~ \
$(keys 'write /mnt/made.txt by taaj') ret ~ $(keys 'mkdir /mnt/made') ret ~ $(keys 'rm /mnt/hello.txt') ret ~ \
$(keys 'ls /mnt/dir') ret ~"

"$EXFATMAKE" "$LOG.volume.img" || fail "exfatmake could not make the volume"
if command -v fsck.exfat > /dev/null 2>&1; then
    fsck.exfat -n "$LOG.volume.img" > "$LOG.fsck" 2>&1 || { cat "$LOG.fsck"; fail "fsck.exfat finds exfatmake's volume damaged"; }
    echo "mnt-exfat: fsck.exfat finds exfatmake's volume clean"
else
    echo "mnt-exfat: no fsck.exfat here: exfatmake's volume is not held to it (exfat-check does that)"
fi

# boot WHAT DEVICE FILE START: one boot with FILE as the second disk on
# DEVICE, its exFAT volume at sector START; then FILE checked against
# what it was.
boot() {
    what=$1 device=$2 file=$3 start=$4 log="$LOG.$1"
    cp "$file" "$file.before"
    echo "Booting $ARCH with $what on a second disk (log: $log)..."
    if [ "$ARCH" = aarch64 ]; then
        KEYS="$KEYS" QEMU_ARGS="-drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 -drive file=$file,format=raw,if=none,id=m0 -device $device,drive=m0" \
            "$HERE/aarch64-boot.sh" "$IMAGE" "$log" 90
    else
        DISK="$DISK" SMP=1 KEYS="$KEYS" QEMU_ARGS="-drive file=$file,format=raw,if=none,id=m0 -device $device,drive=m0" \
            "$HERE/qemu-boot.sh" "$IMAGE" "$log" 60
    fi
    said() {
        grep -aEq "$1" "$log" || fail "$what: $2"
    }
    said "\[mnt\] ready: install\.disk's exFAT at sectors $start to [0-9]+, [0-9]+ of 8192 KiB free, at /mnt, read only" "mnt did not find the exFAT volume"
    said ' hello\.txt.?$' "ls /mnt did not list hello.txt"
    said ' alongername\.text.?$' "ls /mnt did not list the long name"
    said ' straight\.txt.?$' "ls /mnt did not list straight.txt"
    said '^hello from the host' "cat did not read hello.txt"
    said '^a name longer than eight and three' "cat did not read the file with a long name"
    said '^a note in a directory' "cat did not read dir/note.txt"
    said '/mnt/big\.txt: 3000 lines, 18000 words, 78000 bytes' "wc did not count big.txt (clusters apart) right"
    said '/mnt/straight\.txt: 3000 lines, 18000 words, 78000 bytes' "wc did not count straight.txt (no chain) right"
    said 'made\.txt: the files are read-only here' "write was not refused as read-only"
    said 'mkdir: /mnt/made: the files are read-only here' "mkdir was not refused as read-only"
    said 'rm: /mnt/hello\.txt: the files are read-only here' "rm was not refused as read-only"
    said ' note\.txt.?$' "ls /mnt/dir did not list note.txt"
    cmp -s "$file" "$file.before" || fail "$what: the disk was changed - nothing may be written"
    rm -f "$file.before"
    echo "mnt-exfat: $what: read, every change refused, the disk unchanged"
}

# 1: one exFAT volume, the whole disk.
cp "$LOG.volume.img" "$LOG.whole.img"
if [ "$ARCH" = aarch64 ]; then WHOLE_DEVICE=virtio-blk-pci PARTED_DEVICE=virtio-blk-pci; else WHOLE_DEVICE=virtio-blk-pci PARTED_DEVICE="nvme,serial=taajexfat"; fi
boot whole $WHOLE_DEVICE "$LOG.whole.img" 0

# 2: an MBR, and an exFAT partition (type 0x07) at 1 MiB.
rm -f "$LOG.parted.img"
dd if=/dev/zero of="$LOG.parted.img" bs=1M count=12 2>/dev/null
SECTORS=$(($(wc -c < "$LOG.volume.img") / 512))
printf 'label: dos\nstart=2048, size=%s, type=7\n' "$SECTORS" | sfdisk -q "$LOG.parted.img" || fail "sfdisk could not make the partition table"
dd if="$LOG.volume.img" of="$LOG.parted.img" bs=512 seek=2048 conv=notrunc 2>/dev/null
boot parted "$PARTED_DEVICE" "$LOG.parted.img" 2048

rm -f "$LOG.volume.img" "$LOG.whole.img" "$LOG.parted.img"
exit 0
