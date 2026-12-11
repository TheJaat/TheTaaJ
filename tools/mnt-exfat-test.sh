#!/bin/sh
# mnt-exfat-test.sh - /mnt on exFAT (TheTaaJ J119): an exFAT volume made
# on this host, on a second disk, read and written by the machine's
# programs, then held here to fsck.exfat and read back; and one left
# dirty, which mnt must serve read only. The step after
# kernel64/scripts/mnt-test.sh's FAT boots, in mnt64-test and
# aarch64-mnt-test.
#
#   usage: mnt-exfat-test.sh ARCH IMAGE DISK LOG EXFATMAKE SCRIPTS FATTOOL
#
# ARCH, IMAGE, DISK and LOG as mnt-test.sh's; EXFATMAKE the fat crate's
# examples/exfatmake (the volume is made by the crate's own builder, so
# making it needs nothing from exfatprogs); SCRIPTS kernel64/scripts, for
# qemu-boot.sh and aarch64-boot.sh; FATTOOL the crate's examples/fattool,
# which reads the volume back here.
#
# Two boots, the system disk as for every test and a second disk:
#
#   1. the volume as the whole disk, on virtio. Typed at the shell:
#
#        ls /mnt                               what exfatmake put there
#        cat /mnt/hello.txt                    read
#        wc /mnt/big.txt                       78000 bytes, clusters apart
#        write /mnt/made.txt written by taaj   a file made
#        mkdir /mnt/made                       a directory made
#        cp /mnt/hello.txt /mnt/made/copy.txt  a file copied into it
#        cp /mnt/big.txt /mnt/made/big.txt     78000 bytes written
#        mv /mnt/dir/note.txt /mnt/made/note.txt     moved across directories
#        mv /mnt/alongername.text /mnt/renamed.text  renamed in place
#        rm /mnt/straight.txt                  removed
#        cat /mnt/ppp...                       a name of 100 bytes (J118)
#        cp /mnt/ppp... /mnt/made              one made
#        mv /mnt/made/ppp... /mnt/made/qqq...  renamed (100 q's)
#        rm /mnt/kkk...                        one removed
#        ls /mnt/made
#
#      Then here: fsck.exfat finds the volume clean (if it is installed;
#      else the reader's own checks only), its dirty flag is clear, and
#      each file reads back as written;
#
#   2. the volume with its dirty flag set (as a stick pulled out while it
#      was written leaves it), in an MBR partition (type 0x07) at 1 MiB,
#      on NVMe (on AArch64, virtio over PCIe): mnt must say it is read
#      only and why, read it, refuse a write - and the disk be byte for
#      byte as it was.

set -u
ARCH=$1
IMAGE=$2
DISK=$3
LOG=$4
EXFATMAKE=$5
HERE=$6
FATTOOL=$7

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

# The keys that type a text: the kernel's key-names.py, which knows
# every character on a US keyboard ('*' is Shift-8).
keys() {
    python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"
}

# Names past 64 bytes (J118): 100 p's to read and copy, 100 k's to remove,
# 100 q's to rename the copy to - typed whole (the shell's wildcards do
# not reach into a mount; 255 letters would outlast the boot: 255 is the
# host tests' and longnames64-test's).
Q100=$(printf 'q%.0s' $(seq 100))
P100=$(printf 'p%.0s' $(seq 100))
K100=$(printf 'k%.0s' $(seq 100))

WRITTEN_KEYS="$(keys 'ls /mnt') ret ~ $(keys 'cat /mnt/hello.txt') ret ~ $(keys 'wc /mnt/big.txt') ret ~ \
$(keys 'write /mnt/made.txt written by taaj') ret ~ $(keys 'mkdir /mnt/made') ret ~ \
$(keys 'cp /mnt/hello.txt /mnt/made/copy.txt') ret ~ $(keys 'cp /mnt/big.txt /mnt/made/big.txt') ret ~ \
$(keys 'mv /mnt/dir/note.txt /mnt/made/note.txt') ret ~ $(keys 'mv /mnt/alongername.text /mnt/renamed.text') ret ~ \
$(keys 'rm /mnt/straight.txt') ret ~ $(keys "cat /mnt/$P100") ret ~ $(keys "cp /mnt/$P100 /mnt/made") ret ~ \
$(keys "mv /mnt/made/$P100 /mnt/made/$Q100") ret ~ $(keys "rm /mnt/$K100") ret ~ $(keys 'ls /mnt/made') ret ~"

DIRTY_KEYS="$(keys 'ls /mnt') ret ~ $(keys 'cat /mnt/hello.txt') ret ~ $(keys 'write /mnt/made.txt by taaj') ret ~ \
$(keys 'rm /mnt/hello.txt') ret ~"

# (exfatprogs is in /usr/sbin, which a user's PATH may not have.)
PATH=$PATH:/usr/sbin:/sbin
FSCK=$(command -v fsck.exfat || true)

"$EXFATMAKE" "$LOG.volume.img" || fail "exfatmake could not make the volume"
if [ -n "$FSCK" ]; then
    "$FSCK" -n "$LOG.volume.img" > "$LOG.fsck" 2>&1 || { cat "$LOG.fsck"; fail "fsck.exfat finds exfatmake's volume damaged"; }
    echo "mnt-exfat: fsck.exfat finds exfatmake's volume clean"
else
    echo "mnt-exfat: no fsck.exfat here (sudo apt install exfatprogs): the volumes are not held to it"
fi
"$FATTOOL" "$LOG.volume.img" exfat cat big.txt > "$LOG.big" || fail "fattool cannot read exfatmake's big.txt"

# boot WHAT DEVICE FILE KEYS: one boot with FILE as the second disk on
# DEVICE, KEYS typed.
boot() {
    what=$1 device=$2 file=$3 typed=$4 log="$LOG.$1"
    echo "Booting $ARCH with $what on a second disk (log: $log)..."
    if [ "$ARCH" = aarch64 ]; then
        KEYS="$typed" QEMU_ARGS="-drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 -drive file=$file,format=raw,if=none,id=m0 -device $device,drive=m0" \
            "$HERE/aarch64-boot.sh" "$IMAGE" "$log" 200
    else
        DISK="$DISK" SMP=1 KEYS="$typed" QEMU_ARGS="-drive file=$file,format=raw,if=none,id=m0 -device $device,drive=m0" \
            "$HERE/qemu-boot.sh" "$IMAGE" "$log" 150
    fi
}

said() {
    grep -aEq "$1" "$log" || fail "$what: $2"
}

# Byte 106 of the boot sector at SECTOR: the volume's flags; 2 is
# VolumeDirty.
flags() {
    od -An -tu1 -j $(($2 * 512 + 106)) -N1 "$1" | tr -d ' '
}

read_back() {
    "$FATTOOL" "$image" exfat cat "$1" 2>/dev/null
}

# 1: written, the whole disk.
if [ "$ARCH" = aarch64 ]; then WHOLE_DEVICE=virtio-blk-pci PARTED_DEVICE=virtio-blk-pci; else WHOLE_DEVICE=virtio-blk-pci PARTED_DEVICE="nvme,serial=taajexfat"; fi
image="$LOG.whole.img"
cp "$LOG.volume.img" "$image"
boot whole "$WHOLE_DEVICE" "$image" "$WRITTEN_KEYS"
said "\[mnt\] ready: install\.disk's exFAT at sectors 0 to [0-9]+, [0-9]+ of 8192 KiB free, at /mnt.?$" "mnt did not mount the exFAT volume"
grep -aq "exFAT volume is read only" "$log" && fail "$what: mnt mounted the volume read only"
said ' hello\.txt.?$' "ls /mnt did not list hello.txt"
said '^hello from the host' "cat did not read hello.txt"
said '/mnt/big\.txt: 3000 lines, 18000 words, 78000 bytes' "wc did not count big.txt"
said '/mnt/made\.txt: 16 bytes' "write did not write made.txt"
said ' copy\.txt.?$' "ls /mnt/made did not list the copy"
said ' note\.txt.?$' "ls /mnt/made did not list the moved note"
if [ -n "$FSCK" ]; then
    "$FSCK" -n "$image" > "$log.fsck" 2>&1 || { cat "$log.fsck"; fail "$what: fsck.exfat finds the written volume damaged"; }
fi
[ $(( $(flags "$image" 0) & 2 )) = 0 ] || fail "$what: the volume is still marked dirty"
[ "$(read_back made.txt)" = "written by taaj" ] || fail "$what: made.txt is not as written"
[ "$(read_back made/copy.txt)" = "hello from the host" ] || fail "$what: the copy is not on the disk"
read_back made/big.txt | cmp -s - "$LOG.big" || fail "$what: the copy of big.txt is not big.txt"
[ "$(read_back made/note.txt)" = "a note in a directory" ] || fail "$what: the moved note is not in made/"
[ "$(read_back renamed.text)" = "a name longer than eight and three" ] || fail "$what: the renamed file is not there"
said '^kept for the host' "cat did not read the file of a 100-byte name"
[ "$(read_back "made/$Q100")" = "kept for the host" ] || fail "$what: the long name copied and renamed (100 q's) is not there as written"
[ "$(read_back "$P100")" = "kept for the host" ] || fail "$what: the 100-byte name is not there any more"
tree=$("$FATTOOL" "$image" exfat tree) || fail "$what: the reader cannot walk the written volume"
for gone in alongername.text straight.txt dir/note.txt "$K100" "made/$P100"; do
    if echo "$tree" | grep -q " $gone\( \|$\)"; then fail "$what: $gone is still there"; fi
done
echo "mnt-exfat: whole: written by the machine, $([ -n "$FSCK" ] && echo 'clean by fsck.exfat, ')read back as written"

# 2: dirty, in an MBR partition: read only.
image="$LOG.parted.img"
rm -f "$image"
dd if=/dev/zero of="$image" bs=1M count=12 2>/dev/null
SECTORS=$(($(wc -c < "$LOG.volume.img") / 512))
printf 'label: dos\nstart=2048, size=%s, type=7\n' "$SECTORS" | sfdisk -q "$image" || fail "sfdisk could not make the partition table"
dd if="$LOG.volume.img" of="$image" bs=512 seek=2048 conv=notrunc 2>/dev/null
printf '\002' | dd of="$image" bs=1 seek=$((2048 * 512 + 106)) conv=notrunc 2>/dev/null
[ "$(flags "$image" 2048)" = 2 ] || fail "the dirty flag was not set"
cp "$image" "$image.before"
boot dirty "$PARTED_DEVICE" "$image" "$DIRTY_KEYS"
said "\[mnt\] ready: install\.disk's exFAT at sectors 2048 to [0-9]+, [0-9]+ of 8192 KiB free, at /mnt" "mnt did not find the exFAT partition"
said "\[mnt\] install\.disk's exFAT volume is read only: it was not put away cleanly" "mnt did not say the dirty volume is read only, and why"
said '^hello from the host' "cat did not read hello.txt"
said 'made\.txt: the files are read-only here' "write was not refused as read-only"
said 'rm: /mnt/hello\.txt: the files are read-only here' "rm was not refused as read-only"
cmp -s "$image" "$image.before" || fail "$what: the dirty volume was changed"
echo "mnt-exfat: dirty: read only, and said why; read, every change refused, the disk unchanged"

rm -f "$LOG.volume.img" "$LOG.whole.img" "$LOG.parted.img" "$LOG.parted.img.before" "$LOG.big" "$LOG.fsck"
exit 0
