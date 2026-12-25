#!/bin/sh
# mnt-taajfs-test.sh - a second TaajFS disk written (TheTaaJ J67,
# j67-taajfs-1): a disk of files made here by tfstool - one volume, the
# whole disk, no EFI system partition - at /mnt/disk, written by the
# machine's programs; then here tfstool reads what they wrote, and its
# fsck finds the volume clean. Then the same disk holding a hibernation
# image (var/hibernate): another system's, asleep - only read, saying
# why, and not changed. The step after mnt-ntfs-test.sh, in mnt64-test
# and aarch64-mnt-test. (An installed system's disk, with its EFI system
# partition, stays only read: stickinstall64-test.)
#
#   usage: mnt-taajfs-test.sh ARCH IMAGE DISK LOG SCRIPTS TFSTOOL
#
# ARCH, IMAGE, DISK and LOG as mnt-test.sh's; SCRIPTS kernel64/scripts,
# for qemu-boot.sh and aarch64-boot.sh; TFSTOOL the host tool. Typed:
#
#   ls /mnt/disk
#   cat /mnt/disk/hello.txt
#   write /mnt/disk/made.txt written by taaj    a file made
#   cat /mnt/disk/made.txt
#   mkdir /mnt/disk/newdir                      a directory made
#   cp /mnt/disk/dir/inside.txt /mnt/disk/newdir/copy.txt
#   cp /bin/ls /mnt/disk/ls.bin                 some hundreds of KiB
#   mv /mnt/disk/old.txt /mnt/disk/newdir/moved.txt
#   rm /mnt/disk/gone.txt                       removed
#   ls /mnt/disk/newdir
#   ls /mnt/disk

set -u
ARCH=$1
IMAGE=$2
DISK=$3
LOG=$4
HERE=$5
TFSTOOL=$6

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

keys() {
    python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"
}

file=$LOG.img
rm -f "$file" "$file.before"
"$TFSTOOL" mkfs "$file" 8192 > "$LOG.mkfs" 2>&1 || { cat "$LOG.mkfs"; fail "tfstool could not make the volume"; }
printf 'hello from the host\n' > "$LOG.hello"
printf 'one inside a directory\n' > "$LOG.inside"
printf 'to be moved\n' > "$LOG.old"
printf 'to be removed\n' > "$LOG.gone"
"$TFSTOOL" put "$file" hello.txt "$LOG.hello" > /dev/null \
    && "$TFSTOOL" mkdir "$file" dir > /dev/null \
    && "$TFSTOOL" put "$file" dir/inside.txt "$LOG.inside" > /dev/null \
    && "$TFSTOOL" put "$file" old.txt "$LOG.old" > /dev/null \
    && "$TFSTOOL" put "$file" gone.txt "$LOG.gone" > /dev/null || fail "tfstool could not fill the volume"
rm -f "$LOG.hello" "$LOG.inside" "$LOG.old" "$LOG.gone" "$LOG.mkfs"
cp "$file" "$file.before"

if [ "$ARCH" = aarch64 ]; then DEVICE=virtio-blk-pci; else DEVICE="nvme,serial=taajtfs"; fi
boot() { # boot LOG KEYS
    echo "Booting $ARCH with a TaajFS disk of files beside the system's (log: $1)..."
    if [ "$ARCH" = aarch64 ]; then
        KEYS="$2" QEMU_ARGS="-drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 -drive file=$file,format=raw,if=none,id=m0 -device $DEVICE,drive=m0" \
            "$HERE/aarch64-boot.sh" "$IMAGE" "$1" 150
    else
        DISK="$DISK" SMP=1 KEYS="$2" QEMU_ARGS="-drive file=$file,format=raw,if=none,id=m0 -device $DEVICE,drive=m0" \
            "$HERE/qemu-boot.sh" "$IMAGE" "$1" 100
    fi
}

log=$LOG.boot
said() {
    grep -aEq "$1" "$log" || fail "taajfs: $2"
}
KEYS="$(keys 'ls /mnt/disk') ret ~ $(keys 'cat /mnt/disk/hello.txt') ret ~ $(keys 'write /mnt/disk/made.txt written by taaj') ret ~ \
$(keys 'cat /mnt/disk/made.txt') ret ~ $(keys 'mkdir /mnt/disk/newdir') ret ~ $(keys 'cp /mnt/disk/dir/inside.txt /mnt/disk/newdir/copy.txt') ret ~ \
$(keys 'cp /bin/ls /mnt/disk/ls.bin') ret ~ $(keys 'mv /mnt/disk/old.txt /mnt/disk/newdir/moved.txt') ret ~ $(keys 'rm /mnt/disk/gone.txt') ret ~ \
$(keys 'ls /mnt/disk/newdir') ret ~ $(keys 'ls /mnt/disk') ret ~ $(keys 'echo == end ==') ret ~"
boot "$log" "$KEYS"
said '^== end ==' "the steps did not all run"
said "\[mnt\] ready: disk 1's TaajFS at sectors 0 to [0-9]+, at /mnt/disk, read-write.?$" "mnt did not mount the disk of files to be written"
grep -aq "disk 1: only read" "$log" && fail "taajfs: mnt mounted the disk of files only to be read"
said ' hello\.txt.?$' "ls /mnt/disk did not list hello.txt"
said '^hello from the host' "cat did not read hello.txt"
said '/mnt/disk/made\.txt: 16 bytes' "write did not write made.txt"
said '^written by taaj' "cat did not read made.txt back"
grep -aEq '^(mkdir|cp|mv|rm): ' "$log" && fail "taajfs: mkdir, cp, mv or rm failed"
said ' copy\.txt.?$' "ls /mnt/disk/newdir did not list the copy"
said ' moved\.txt.?$' "ls /mnt/disk/newdir did not list the moved file"
# (Listed once: by the first ls, before the rm.)
[ "$(grep -acE ' gone\.txt.?$' "$log")" = 1 ] || fail "taajfs: ls still lists gone.txt"
# Here: what TheTaaJ wrote, read by tfstool, and the volume clean.
cmp -s "$file" "$file.before" && fail "taajfs: nothing was written"
(
    set -e
    [ "$("$TFSTOOL" get "$file" made.txt)" = "written by taaj" ]
    [ "$("$TFSTOOL" get "$file" newdir/copy.txt)" = "one inside a directory" ]
    [ "$("$TFSTOOL" get "$file" newdir/moved.txt)" = "to be moved" ]
    [ "$("$TFSTOOL" get "$file" hello.txt)" = "hello from the host" ]
    ! "$TFSTOOL" get "$file" gone.txt > /dev/null 2>&1
    ! "$TFSTOOL" get "$file" old.txt > /dev/null 2>&1
    [ "$("$TFSTOOL" get "$file" ls.bin | wc -c)" -gt 10000 ]
) || fail "taajfs: tfstool does not read what TheTaaJ wrote"
"$TFSTOOL" fsck "$file" > "$LOG.fsck" 2>&1 || { cat "$LOG.fsck"; fail "taajfs: tfstool fsck finds what TheTaaJ wrote damaged"; }
echo "mnt-taajfs: a disk of files written at /mnt/disk - a file made and read back, a directory made, files copied, moved and removed; tfstool reads it all, its fsck clean"

# 2. The same disk with a hibernation image on it: a system asleep there
# trusts that its disk does not change - only read, and why said.
printf 'not a real image\n' > "$LOG.hib"
"$TFSTOOL" mkdir "$file" var > /dev/null 2>&1
"$TFSTOOL" put "$file" var/hibernate "$LOG.hib" > /dev/null || fail "tfstool could not put var/hibernate"
rm -f "$LOG.hib"
cp "$file" "$file.before"
log=$LOG.hibernated
KEYS="$(keys 'cat /mnt/disk/made.txt') ret ~ $(keys 'write /mnt/disk/after.txt by taaj') ret ~ $(keys 'rm /mnt/disk/made.txt') ret ~ $(keys 'echo == end ==') ret ~"
boot "$log" "$KEYS"
said '^== end ==' "the hibernated disk's steps did not all run"
said "\[mnt\] ready: disk 1's TaajFS at sectors 0 to [0-9]+, at /mnt/disk, read only.?$" "mnt did not mount the hibernated disk only to be read"
said "\[mnt\] disk 1: only read - a system hibernated on it \(/var/hibernate is there\)" "mnt did not say why the hibernated disk is only read"
said '^written by taaj' "cat did not read made.txt on the hibernated disk"
said 'after\.txt: ' "write was not refused on the hibernated disk"
cmp -s "$file" "$file.before" || fail "taajfs: the hibernated disk was changed"
rm -f "$file" "$file.before" "$LOG.fsck"
echo "mnt-taajfs: the same disk with a hibernation image: only read, said why, not changed"
