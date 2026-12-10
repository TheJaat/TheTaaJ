#!/bin/sh
# mnt-ext4-test.sh - /mnt on ext4 (TheTaaJ J119): an ext4 volume made on
# this host by mkfs.ext4 -d (no root needed), in a Linux partition (MBR
# type 0x83) at 1 MiB of a second disk, read by the machine's programs -
# links followed, a hashed directory searched - and not written. The
# step after mnt-exfat-test.sh, in mnt64-test and aarch64-mnt-test.
#
#   usage: mnt-ext4-test.sh ARCH IMAGE DISK LOG SCRIPTS
#
# ARCH, IMAGE, DISK and LOG as mnt-test.sh's; SCRIPTS kernel64/scripts,
# for qemu-boot.sh and aarch64-boot.sh. Without e2fsprogs it says so and
# boots nothing.
#
# The volume: ext4 as mkfs.ext4 makes it (64bit, metadata_csum, extents,
# a journal), 4 KiB blocks, with hello.txt, big.txt (3000 lines),
# deep/a/b/c/bottom, many/ (3000 names, given a hash index by e2fsck -D),
# a fast link (link -> hello.txt) and a slow one (longlink, a target of 63
# bytes, too long for the inode to hold). Typed at the shell:
#
#   ls /mnt
#   cat /mnt/hello.txt
#   wc /mnt/big.txt
#   cat /mnt/many/n2999                  through the hash index
#   cat /mnt/deep/a/b/c/bottom
#   cat /mnt/link                        a fast link, followed
#   cat /mnt/longlink                    a slow one
#   cat /mnt/ppp...                      a name of 100 bytes (J118)
#   write /mnt/made.txt by taaj          refused: read only
#
# Then here: the disk is byte for byte as it was.

set -u
ARCH=$1
IMAGE=$2
DISK=$3
LOG=$4
HERE=$5

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

PATH=$PATH:/usr/sbin:/sbin
for tool in mkfs.ext4 e2fsck sfdisk; do
    command -v $tool > /dev/null || { echo "mnt-ext4: $tool is not installed (sudo apt install e2fsprogs fdisk): not checked"; exit 0; }
done

# The keys that type a text: the kernel's key-names.py, which knows
# every character on a US keyboard ('*' is Shift-8).
keys() {
    python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"
}

KEYS="$(keys 'ls /mnt') ret ~ $(keys 'cat /mnt/hello.txt') ret ~ $(keys 'wc /mnt/big.txt') ret ~ \
$(keys 'cat /mnt/many/n2999') ret ~ $(keys 'cat /mnt/deep/a/b/c/bottom') ret ~ $(keys 'cat /mnt/link') ret ~ \
$(keys 'cat /mnt/longlink') ret ~ $(keys "cat /mnt/$(printf 'p%.0s' $(seq 100))") ret ~ $(keys 'write /mnt/made.txt by taaj') ret ~"

TREE=$LOG.tree
rm -rf "$TREE"
mkdir -p "$TREE/deep/a/b/c" "$TREE/many"
printf 'hello from the host\n' > "$TREE/hello.txt"
seq -f 'line %04g of the big file' 0 2999 > "$TREE/big.txt"
printf 'the bottom of a deep tree\n' > "$TREE/deep/a/b/c/bottom"
i=0
while [ $i -lt 3000 ]; do
    printf 'name %s of the many\n' $i > "$TREE/many/n$i"
    i=$((i + 1))
done
ln -s hello.txt "$TREE/link"
# A name of 255 bytes (J118), opened through the shell's wildcard.
printf 'kept for the host\n' > "$TREE/$(printf 'p%.0s' $(seq 100))"
# (A target of 60 bytes or more does not fit in the inode; each name in
# it within the file protocol's 64 bytes.)
LONG="first directory of a long target/second directory of it"
mkdir -p "$TREE/$LONG"
printf 'the far end of a slow link\n' > "$TREE/$LONG/farther"
ln -s "$LONG/farther" "$TREE/longlink"

VOLUME=$LOG.volume.img
rm -f "$VOLUME"
mkfs.ext4 -q -F -b 4096 -N 4000 -L taajext4 -d "$TREE" "$VOLUME" 24M > "$LOG.mkfs" 2>&1 || { cat "$LOG.mkfs"; fail "mkfs.ext4 could not make the volume"; }
e2fsck -f -y -D "$VOLUME" > /dev/null 2>&1
[ $? -le 1 ] || fail "e2fsck -D could not index the volume's directories"
e2fsck -f -n "$VOLUME" > "$LOG.fsck" 2>&1 || { cat "$LOG.fsck"; fail "e2fsck finds the volume damaged"; }
rm -rf "$TREE"

file=$LOG.parted.img
rm -f "$file"
dd if=/dev/zero of="$file" bs=1M count=26 2>/dev/null
printf 'label: dos\nstart=2048, size=%s, type=83\n' $(($(wc -c < "$VOLUME") / 512)) | sfdisk -q "$file" || fail "sfdisk could not make the partition table"
dd if="$VOLUME" of="$file" bs=512 seek=2048 conv=notrunc 2>/dev/null
rm -f "$VOLUME"
cp "$file" "$file.before"

if [ "$ARCH" = aarch64 ]; then DEVICE=virtio-blk-pci; else DEVICE="nvme,serial=taajext4"; fi
log=$LOG.boot
echo "Booting $ARCH with ext4 in a Linux partition on a second disk (log: $log)..."
if [ "$ARCH" = aarch64 ]; then
    KEYS="$KEYS" QEMU_ARGS="-drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 -drive file=$file,format=raw,if=none,id=m0 -device $DEVICE,drive=m0" \
        "$HERE/aarch64-boot.sh" "$IMAGE" "$log" 150
else
    DISK="$DISK" SMP=1 KEYS="$KEYS" QEMU_ARGS="-drive file=$file,format=raw,if=none,id=m0 -device $DEVICE,drive=m0" \
        "$HERE/qemu-boot.sh" "$IMAGE" "$log" 100
fi

said() {
    grep -aEq "$1" "$log" || fail "ext4: $2"
}
said "\[mnt\] ready: install\.disk's ext4 at sectors 2048 to [0-9]+, [0-9]+ of [0-9]+ KiB free, at /mnt, read only" "mnt did not mount the ext4 partition"
said ' hello\.txt.?$' "ls /mnt did not list hello.txt"
said ' many/?.?$' "ls /mnt did not list many"
said '^hello from the host' "cat did not read hello.txt"
said '/mnt/big\.txt: 3000 lines, 18000 words, 78000 bytes' "wc did not count big.txt"
said '^name 2999 of the many' "cat did not find many/n2999 through the hash index"
said '^the bottom of a deep tree' "cat did not read the deep file"
[ "$(grep -ac '^hello from the host' "$log")" -ge 2 ] || fail "ext4: cat did not follow the fast link"
said '^the far end of a slow link' "cat did not follow the slow link"
said '^kept for the host' "cat did not read the file of a 100-byte name"
said 'made\.txt: the files are read-only here' "write was not refused as read-only"
cmp -s "$file" "$file.before" || fail "ext4: the disk was changed"
rm -f "$file" "$file.before" "$LOG.mkfs" "$LOG.fsck"
echo "mnt-ext4: read through a Linux partition - a hashed directory, a deep tree, fast and slow links - every change refused, the disk unchanged"
exit 0
