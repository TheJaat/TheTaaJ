#!/bin/sh
# mnt-ext4-test.sh - /mnt on ext4 (TheTaaJ J119): an ext4 volume made on
# this host by mkfs.ext4 -d (no root needed), in a Linux partition (MBR
# type 0x83) at 1 MiB of a second disk, read by the machine's programs -
# links followed, a hashed directory searched - and written through its
# journal (ext4-3). The step after mnt-exfat-test.sh, in mnt64-test and
# aarch64-mnt-test.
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
#   write /mnt/made.txt written by taaj  a file made and written (ext4-3)
#   cat /mnt/made.txt
#   write /mnt/gone.txt to go            made, then
#   rm /mnt/gone.txt                     removed
#   write /mnt/many/added by taaj        a name more in the hashed one
#   rm /mnt/many/n1500                   and one fewer
#   mkdir /mnt/newdir                    a directory made
#   mv /mnt/made.txt /mnt/newdir/moved.txt   moved across directories
#   mv /mnt/big.txt /mnt/renamed.txt     renamed in place
#   mkdir /mnt/empty                     made, then
#   rm /mnt/empty                        removed
#   ls /mnt/newdir                       moved.txt
#   ls /mnt                              made.txt, gone.txt not there
#   ln -s hello.txt /mnt/newlink         a fast symbolic link (ext4-4)
#   cat /mnt/newlink                     followed
#   ln /mnt/renamed.txt /mnt/hard        a hard link
#   attr set /mnt/hello.txt colour blue  an extended attribute (ext4-5):
#   attr get /mnt/hello.txt colour       user.colour, read back raw (hex)
#
# Then here: e2fsck -fn finds the volume clean, and debugfs reads it as
# TheTaaJ left it. And a second boot, of an unclean volume (ext4-2): read
# only, saying why, and not changed.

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
$(keys 'cat /mnt/longlink') ret ~ $(keys "cat /mnt/$(printf 'p%.0s' $(seq 100))") ret ~ \
$(keys 'write /mnt/made.txt written by taaj') ret ~ $(keys 'cat /mnt/made.txt') ret ~ $(keys 'write /mnt/gone.txt to go') ret ~ \
$(keys 'rm /mnt/gone.txt') ret ~ $(keys 'write /mnt/many/added by taaj') ret ~ $(keys 'rm /mnt/many/n1500') ret ~ \
$(keys 'mkdir /mnt/newdir') ret ~ $(keys 'mv /mnt/made.txt /mnt/newdir/moved.txt') ret ~ $(keys 'mv /mnt/big.txt /mnt/renamed.txt') ret ~ \
$(keys 'mkdir /mnt/empty') ret ~ $(keys 'rm /mnt/empty') ret ~ $(keys 'ls /mnt/newdir') ret ~ $(keys 'ls /mnt') ret ~ \
$(keys 'ln -s hello.txt /mnt/newlink') ret ~ $(keys 'cat /mnt/newlink') ret ~ $(keys 'ln /mnt/renamed.txt /mnt/hard') ret ~ \
$(keys 'attr set /mnt/hello.txt colour blue') ret ~ $(keys 'attr get /mnt/hello.txt colour') ret ~"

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
# What mkfs.ext4 made, with this host's defaults: the features written.
dumpe2fs -h "$VOLUME" 2>/dev/null | grep -E '^(Filesystem features|Block size):' | sed 's/^/mnt-ext4: /'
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
said "\[mnt\] ready: install\.disk's ext4 at sectors 2048 to [0-9]+, [0-9]+ of [0-9]+ KiB free, at /mnt.?$" "mnt did not mount the ext4 partition to be written"
said ' hello\.txt.?$' "ls /mnt did not list hello.txt"
said ' many/?.?$' "ls /mnt did not list many"
said '^hello from the host' "cat did not read hello.txt"
said '/mnt/big\.txt: 3000 lines, 18000 words, 78000 bytes' "wc did not count big.txt"
said '^name 2999 of the many' "cat did not find many/n2999 through the hash index"
said '^the bottom of a deep tree' "cat did not read the deep file"
[ "$(grep -ac '^hello from the host' "$log")" -ge 2 ] || fail "ext4: cat did not follow the fast link"
said '^the far end of a slow link' "cat did not follow the slow link"
said '^kept for the host' "cat did not read the file of a 100-byte name"
said '/mnt/made\.txt: 16 bytes' "write did not write made.txt"
said '^written by taaj' "cat did not read made.txt back"
said '/mnt/gone\.txt: 6 bytes' "write did not write gone.txt"
said '/mnt/many/added: 8 bytes' "write did not write a name into the hashed directory"
grep -aEq '^(rm: /mnt/gone|rm: /mnt/many|mkdir: /mnt/newdir: |mv: |rm: /mnt/empty)' "$log" && fail "ext4: rm, mkdir or mv failed"
grep -aEq ' gone\.txt.?$' "$log" && fail "ext4: ls still lists gone.txt"
said ' moved\.txt.?$' "ls /mnt/newdir did not list the moved file"
grep -aEq '^ln: ' "$log" && fail "ext4: ln failed"
[ "$(grep -ac '^hello from the host' "$log")" -ge 3 ] || fail "ext4: cat did not follow the new link"
grep -aEq '^attr: ' "$log" && fail "ext4: attr failed"
said '^626c7565' "attr get did not read the attribute back"
# Here: the volume taken out of the disk, clean by e2fsck, read by
# debugfs as TheTaaJ left it.
cmp -s "$file" "$file.before" && fail "ext4: nothing was written"
VOLUME=$LOG.after.img
dd if="$file" of="$VOLUME" bs=512 skip=2048 2>/dev/null
truncate -s 24M "$VOLUME"
e2fsck -f -n "$VOLUME" > "$LOG.fsck" 2>&1 || { cat "$LOG.fsck"; fail "ext4: e2fsck -fn finds what TheTaaJ wrote damaged"; }
look() {
    debugfs -R "$1" "$VOLUME" 2>/dev/null
}
(
    set -e
    [ "$(look 'cat newdir/moved.txt')" = "written by taaj" ]
    [ "$(look 'cat many/added')" = "by taaj" ]
    [ "$(look 'cat hello.txt')" = "hello from the host" ]
    [ "$(look 'cat renamed.txt' | wc -l)" = 3000 ]
    for gone in made.txt gone.txt empty big.txt many/n1500; do
        look "stat $gone" 2>&1 | grep -q '^Inode:' && exit 1
    done
    [ "$(look 'ls -p many' | grep -c '^/[1-9]')" = 3002 ]
    look 'stat newlink' | grep -q 'Fast link dest: "hello.txt"'
    look 'stat hard' | grep -q 'Links: 2'
    [ "$(look 'cat hard' | wc -l)" = 3000 ]
    look 'ea_get hello.txt user.colour' | grep -q '^user.colour (4) = "blue"'
) || fail "ext4: debugfs does not read what TheTaaJ wrote"
rm -f "$file" "$file.before" "$LOG.mkfs" "$LOG.fsck" "$VOLUME"
echo "mnt-ext4: read and written through a Linux partition - a hashed directory, a deep tree, fast and slow links; a file made, written, moved, removed; a name added to and taken from a hashed directory; a directory made and removed; a symbolic link and a hard link made; an extended attribute set; e2fsck and debugfs agree"

# 2. Unclean (ext4-2): a volume Linux did not unmount, its last changes
# in its journal only - made by debugfs: a copy changed in place, the
# blocks that changed written into the first's journal as one
# transaction (jo, jw, jc). mnt reads it as the journal's replay leaves
# it, in memory, and the disk stays as it was.
#
#   ls /mnt/newdir                       a directory only the journal has
#   cat /mnt/hello.txt                   rewritten in the journal
#   cat /mnt/newdir/after.txt
if debugfs -w -R "jo" /dev/null 2>&1 | grep -q "Unknown request"; then
    echo "mnt-ext4: this debugfs has no jo/jw: the unclean volume not checked"
    exit 0
fi
TREE=$LOG.tree
rm -rf "$TREE"
mkdir -p "$TREE/dir"
printf 'hello from before\n' > "$TREE/hello.txt"
i=0
while [ $i -lt 40 ]; do
    printf '%s\n' $i > "$TREE/dir/$i"
    i=$((i + 1))
done
VOLUME=$LOG.volume.img
rm -f "$VOLUME"
mkfs.ext4 -q -F -b 4096 -N 256 -L unclean -d "$TREE" "$VOLUME" 8M > "$LOG.mkfs" 2>&1 || { cat "$LOG.mkfs"; fail "mkfs.ext4 could not make the unclean volume"; }
rm -rf "$TREE"
cp "$VOLUME" "$VOLUME.b"
printf 'hello from the journal\n' > "$LOG.hello"
printf 'written after, kept in the journal only\n' > "$LOG.after"
printf 'rm hello.txt\nwrite %s hello.txt\nmkdir newdir\ncd newdir\nwrite %s after.txt\n' "$LOG.hello" "$LOG.after" | debugfs -w -f - "$VOLUME.b" > "$LOG.debugfs" 2>&1 || fail "debugfs could not change the copy"
cmp -l "$VOLUME" "$VOLUME.b" | awk '{ b = int(($1 - 1) / 4096); if (b != last) print b; last = b }' > "$LOG.blocks"
: > "$LOG.data"
while read -r n; do
    dd if="$VOLUME.b" bs=4096 skip="$n" count=1 2> /dev/null >> "$LOG.data"
done < "$LOG.blocks"
printf 'jo -c\njw -b %s %s\njc\n' "$(paste -sd, "$LOG.blocks")" "$LOG.data" | debugfs -w -f - "$VOLUME" > "$LOG.debugfs" 2>&1 || fail "debugfs could not write the journal"
dumpe2fs -h "$VOLUME" 2>/dev/null | grep -q needs_recovery || fail "the volume was not left needing recovery"
rm -f "$VOLUME.b" "$LOG.hello" "$LOG.after" "$LOG.blocks" "$LOG.data" "$LOG.debugfs" "$LOG.mkfs"

file=$LOG.unclean.img
dd if=/dev/zero of="$file" bs=1M count=10 2>/dev/null
printf 'label: dos\nstart=2048, size=%s, type=83\n' $(($(wc -c < "$VOLUME") / 512)) | sfdisk -q "$file" || fail "sfdisk could not make the partition table"
dd if="$VOLUME" of="$file" bs=512 seek=2048 conv=notrunc 2>/dev/null
rm -f "$VOLUME"
cp "$file" "$file.before"
KEYS="$(keys 'ls /mnt/newdir') ret ~ $(keys 'cat /mnt/hello.txt') ret ~ $(keys 'cat /mnt/newdir/after.txt') ret ~ $(keys 'write /mnt/made.txt by taaj') ret ~"
log=$LOG.unclean
echo "Booting $ARCH with an unclean ext4 on a second disk (log: $log)..."
if [ "$ARCH" = aarch64 ]; then
    KEYS="$KEYS" QEMU_ARGS="-drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 -drive file=$file,format=raw,if=none,id=m0 -device $DEVICE,drive=m0" \
        "$HERE/aarch64-boot.sh" "$IMAGE" "$log" 150
else
    DISK="$DISK" SMP=1 KEYS="$KEYS" QEMU_ARGS="-drive file=$file,format=raw,if=none,id=m0 -device $DEVICE,drive=m0" \
        "$HERE/qemu-boot.sh" "$IMAGE" "$log" 100
fi
said "\[mnt\] ready: install\.disk's ext4 at sectors 2048 to [0-9]+, [0-9]+ of [0-9]+ KiB free, at /mnt, read only" "mnt did not mount the unclean volume"
said "\[mnt\] install\.disk's ext4 volume was not unmounted cleanly: its journal \(1 transaction\) replayed in memory, read only" "mnt did not say it replayed the journal"
said ' after\.txt.?$' "ls /mnt/newdir did not list the journal's file"
said '^hello from the journal' "cat read hello.txt as it was before the journal"
said '^written after, kept in the journal only' "cat did not read the journal's file"
said "\[mnt\] install\.disk's ext4 volume is read only: it was not unmounted cleanly" "mnt did not say why the unclean volume is read only"
said 'made\.txt: the files are read-only here' "write was not refused as read-only"
cmp -s "$file" "$file.before" || fail "ext4: the unclean disk was changed"
rm -f "$file" "$file.before"
echo "mnt-ext4: an unclean volume read as its journal's replay leaves it, in memory; the disk unchanged"
exit 0
