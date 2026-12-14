#!/bin/sh
# mnt-ntfs-test.sh - /mnt on NTFS (TheTaaJ J119): an NTFS volume made on
# this host by mkntfs and filled through ntfs-3g (FUSE, no root needed),
# on a second disk laid out as Windows does (mnt-disks-1): a GPT with the
# EFI partition first, Microsoft's reserved one, the files' and one more.
# That last is bigger and encrypted (a BitLocker boot sector), so mnt
# looks at it first and must go on; the EFI partition it must leave alone.
# The type is one exFAT shares, told apart by the boot sector. Read and
# written by the machine's programs (ntfs-2). The step after
# mnt-ext4-test.sh, in mnt64-test and aarch64-mnt-test.
#
#   usage: mnt-ntfs-test.sh ARCH IMAGE DISK LOG SCRIPTS
#
# ARCH, IMAGE, DISK and LOG as mnt-test.sh's; SCRIPTS kernel64/scripts,
# for qemu-boot.sh and aarch64-boot.sh. Without ntfs-3g or FUSE it says
# so and boots nothing.
#
# The volume holds hello.txt (and a hard link to it), big.txt (3000
# lines), deep/a/b/c/bottom, many/ (2000 names: an index of more than
# one level), packed/text.txt (compressed), a link (link -> hello.txt,
# ntfs-3g's own kind), and Long-name-file.txt with the DOS 8.3 name
# LONG-N~1.TXT beside it (as Windows makes them). Typed at the shell:
#
#   ls /mnt
#   cat /mnt/HELLO.TXT                   a name in other letters
#   wc /mnt/big.txt
#   cat /mnt/many/n1999                  through the index
#   cat /mnt/deep/a/b/c/bottom
#   cat /mnt/link                        a link, followed
#   cat /mnt/hardlink                    the same file's other name
#   wc /mnt/packed/text.txt              decompressed
#   cat /mnt/ppp...                      a name of 100 bytes (J118)
#   write /mnt/made.txt written by taaj  a file made and written
#   cat /mnt/made.txt
#   write /mnt/gone.txt to go            made, then
#   rm /mnt/gone.txt                     removed
#   ls /mnt                              made.txt, not gone.txt
#   mkdir /mnt/newdir                    a directory made (ntfs-3)
#   mv /mnt/made.txt /mnt/newdir/moved.txt   moved across directories
#   mv /mnt/big.txt /mnt/renamed.txt     renamed in place
#   mkdir /mnt/empty                     made, then
#   rm /mnt/empty                        removed
#   ls /mnt/newdir                       moved.txt
#   rm /mnt/hardlink                     one of hello.txt's names (ntfs-4)
#   mv /mnt/LONG-N~1.TXT /mnt/short.txt  renamed by its DOS name: both go
#
# Then here: ntfsfix -n finds the volume whole, and ntfs-3g reads it as
# TheTaaJ left it - made.txt there, gone.txt not, the rest as it was.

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
for tool in mkntfs ntfs-3g fusermount sfdisk mkfs.fat mcopy python3; do
    command -v $tool > /dev/null || { echo "mnt-ntfs: $tool is not installed (sudo apt install ntfs-3g fdisk): not checked"; exit 0; }
done
[ -e /dev/fuse ] || { echo "mnt-ntfs: no /dev/fuse here, so ntfs-3g cannot fill a volume: not checked"; exit 0; }

# The keys that type a text: the kernel's key-names.py, which knows
# every character on a US keyboard ('*' is Shift-8).
keys() {
    python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"
}

KEYS="$(keys 'ls /mnt') ret ~ $(keys 'cat /mnt/HELLO.TXT') ret ~ $(keys 'wc /mnt/big.txt') ret ~ \
$(keys 'cat /mnt/many/n1999') ret ~ $(keys 'cat /mnt/deep/a/b/c/bottom') ret ~ $(keys 'cat /mnt/link') ret ~ \
$(keys 'cat /mnt/hardlink') ret ~ $(keys 'wc /mnt/packed/text.txt') ret ~ $(keys "cat /mnt/$(printf 'p%.0s' $(seq 100))") ret ~ \
$(keys 'write /mnt/made.txt written by taaj') ret ~ $(keys 'cat /mnt/made.txt') ret ~ $(keys 'write /mnt/gone.txt to go') ret ~ \
$(keys 'rm /mnt/gone.txt') ret ~ $(keys 'ls /mnt') ret ~ $(keys 'mkdir /mnt/newdir') ret ~ \
$(keys 'mv /mnt/made.txt /mnt/newdir/moved.txt') ret ~ $(keys 'mv /mnt/big.txt /mnt/renamed.txt') ret ~ $(keys 'mkdir /mnt/empty') ret ~ \
$(keys 'rm /mnt/empty') ret ~ $(keys 'ls /mnt/newdir') ret ~ $(keys 'rm /mnt/hardlink') ret ~ \
$(keys 'mv /mnt/LONG-N~1.TXT /mnt/short.txt') ret ~"

VOLUME=$LOG.volume.img
M=$LOG.m
fusermount -u "$M" 2>/dev/null
rm -rf "$VOLUME" "$M"
mkdir -p "$M"
truncate -s 24M "$VOLUME"
mkntfs -F -Q -q -L taajntfs "$VOLUME" > "$LOG.mkntfs" 2>&1 || { cat "$LOG.mkntfs"; fail "mkntfs could not make the volume"; }
ntfs-3g "$VOLUME" "$M" || fail "ntfs-3g could not mount the volume"
(
    set -e
    printf 'hello from the host\n' > "$M/hello.txt"
    ln "$M/hello.txt" "$M/hardlink"
    seq -f 'line %04g of the big file' 0 2999 > "$M/big.txt"
    mkdir -p "$M/deep/a/b/c" "$M/many" "$M/packed"
    printf 'the bottom of a deep tree\n' > "$M/deep/a/b/c/bottom"
    i=0
    while [ $i -lt 2000 ]; do
        printf 'name %s of the many\n' $i > "$M/many/n$i"
        i=$((i + 1))
    done
    python3 -c 'import os,sys; os.setxattr(sys.argv[1], "system.ntfs_attrib_be", (0x800).to_bytes(4, "big"))' "$M/packed"
    seq -f 'a line of text that compresses well, number %g' 1 2000 > "$M/packed/text.txt"
    ln -s hello.txt "$M/link"
    printf 'kept for the host\n' > "$M/$(printf 'p%.0s' $(seq 100))"
    printf 'a long name\n' > "$M/Long-name-file.txt"
    python3 -c 'import os,sys; os.setxattr(sys.argv[1], "system.ntfs_dos_name", b"LONG-N~1.TXT")' "$M/Long-name-file.txt"
) || { fusermount -u "$M"; fail "ntfs-3g could not fill the volume"; }
fusermount -u "$M" || fail "fusermount -u"
rmdir "$M"
LINES=$(seq -f 'a line of text that compresses well, number %g' 1 2000 | wc -l)
WORDS=$(seq -f 'a line of text that compresses well, number %g' 1 2000 | wc -w)
BYTES=$(seq -f 'a line of text that compresses well, number %g' 1 2000 | wc -c)

file=$LOG.parted.img
rm -f "$file"
truncate -s 72M "$file"
SECTORS=$(($(wc -c < "$VOLUME") / 512))
ESP=2048 START=22528 LOCKED=77824
BASIC=EBD0A0A2-B9E5-4433-87C0-68B6B72699C7
printf 'label: gpt\nstart=%s, size=18432, type=U\nstart=20480, size=2048, type=E3C9E316-0B5C-4DB8-817D-F92DF00215AE\nstart=%s, size=%s, type=%s\nstart=%s, size=65536, type=%s\n' \
    $ESP $START $SECTORS $BASIC $LOCKED $BASIC | sfdisk -q "$file" || fail "sfdisk could not make the partition table"
rm -f "$LOG.esp.img"
mkfs.fat -F 16 -C -n SYSTEM "$LOG.esp.img" 9216 > /dev/null || fail "mkfs.fat could not make the EFI partition"
printf 'boot loaders\n' > "$LOG.loader" && mcopy -i "$LOG.esp.img" "$LOG.loader" ::/loader.txt || fail "mtools could not fill the EFI partition"
dd if="$LOG.esp.img" of="$file" bs=512 seek=$ESP conv=notrunc 2>/dev/null
printf '\353\130\220-FVE-FS-' | dd of="$file" bs=1 seek=$((LOCKED * 512)) conv=notrunc 2>/dev/null
dd if="$VOLUME" of="$file" bs=512 seek=$START conv=notrunc 2>/dev/null
rm -f "$VOLUME"
cp "$file" "$file.before"

if [ "$ARCH" = aarch64 ]; then DEVICE=virtio-blk-pci; else DEVICE="nvme,serial=taajntfs"; fi
log=$LOG.boot
echo "Booting $ARCH with NTFS on a second disk laid out as Windows does (log: $log)..."
if [ "$ARCH" = aarch64 ]; then
    KEYS="$KEYS" QEMU_ARGS="-drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 -drive file=$file,format=raw,if=none,id=m0 -device $DEVICE,drive=m0" \
        "$HERE/aarch64-boot.sh" "$IMAGE" "$log" 150
else
    DISK="$DISK" SMP=1 KEYS="$KEYS" QEMU_ARGS="-drive file=$file,format=raw,if=none,id=m0 -device $DEVICE,drive=m0" \
        "$HERE/qemu-boot.sh" "$IMAGE" "$log" 100
fi

said() {
    grep -aEq "$1" "$log" || fail "ntfs: $2"
}
said "\[mnt\] ready: install\.disk's NTFS at sectors $START to [0-9]+, [0-9]+ of [0-9]+ KiB free, at /mnt.?$" "mnt did not mount the NTFS partition to be written"
said ' hello\.txt.?$' "ls /mnt did not list hello.txt"
said ' many/?.?$' "ls /mnt did not list many"
said '/mnt/big\.txt: 3000 lines, 18000 words, 78000 bytes' "wc did not count big.txt"
said '^name 1999 of the many' "cat did not find many/n1999 through the index"
said '^the bottom of a deep tree' "cat did not read the deep file"
[ "$(grep -ac '^hello from the host' "$log")" -ge 3 ] || fail "ntfs: HELLO.TXT, the link and the hard link did not all read hello.txt"
said "/mnt/packed/text\\.txt: $LINES lines, $WORDS words, $BYTES bytes" "wc did not count the compressed file right"
said '^kept for the host' "cat did not read the file of a 100-byte name"
said '/mnt/made\.txt: 16 bytes' "write did not write made.txt"
said '^written by taaj' "cat did not read made.txt back"
said '/mnt/gone\.txt: 6 bytes' "write did not write gone.txt"
grep -aEq 'rm: /mnt/gone' "$log" && fail "ntfs: rm did not remove gone.txt"
grep -aEq ' gone\.txt.?$' "$log" && fail "ntfs: ls still lists gone.txt"
grep -aEq '^(mkdir: /mnt/newdir: |mv: |rm: /mnt/empty|rm: /mnt/hardlink)' "$log" && fail "ntfs: mkdir, mv, rm of a directory or of a hard link failed"
said ' moved\.txt.?$' "ls /mnt/newdir did not list the moved file"
said "\[mnt\] install\.disk, sectors $LOCKED to [0-9]+: encrypted by Windows \(BitLocker\): not mounted" "mnt did not say why the encrypted partition is not mounted"
grep -aEq ' loader\.txt.?$' "$log" && fail "ntfs: /mnt showed the EFI partition"
cmp -s -i $((ESP * 512)):0 -n $((9216 * 1024)) "$file" "$LOG.esp.img" || fail "ntfs: the EFI partition was written"
# Here: the volume taken out of the disk, whole by ntfsfix, and read by
# ntfs-3g as TheTaaJ left it.
cmp -s "$file" "$file.before" && fail "ntfs: nothing was written"
VOLUME=$LOG.after.img
# Exactly the partition: NTFS keeps a copy of its boot sector in its
# last sector, where ntfsfix looks for it.
dd if="$file" of="$VOLUME" bs=512 skip=$START count=$SECTORS 2>/dev/null
ntfsfix -n "$VOLUME" > "$LOG.ntfsfix" 2>&1 || { cat "$LOG.ntfsfix"; fail "ntfs: ntfsfix -n finds the volume damaged"; }
mkdir -p "$M"
ntfs-3g -o ro "$VOLUME" "$M" || fail "ntfs: ntfs-3g cannot mount the volume TheTaaJ wrote"
(
    set -e
    [ "$(cat "$M/newdir/moved.txt")" = "written by taaj" ]
    [ ! -e "$M/made.txt" ] && [ ! -e "$M/gone.txt" ] && [ ! -e "$M/empty" ] && [ ! -e "$M/big.txt" ]
    [ "$(wc -l < "$M/renamed.txt")" = 3000 ]
    [ "$(cat "$M/hello.txt")" = "hello from the host" ]
    [ "$(ls "$M/many" | wc -l)" = 2000 ]
    # One name of two gone, the file kept; a long name and its DOS one
    # gone together (ntfs-3g's link count is the record's, DOS names in).
    [ ! -e "$M/hardlink" ] && [ "$(stat -c %h "$M/hello.txt")" = 1 ]
    [ ! -e "$M/Long-name-file.txt" ] && [ ! -e "$M/LONG-N~1.TXT" ]
    [ "$(cat "$M/short.txt")" = "a long name" ] && [ "$(stat -c %h "$M/short.txt")" = 1 ]
) || { fusermount -u "$M"; fail "ntfs: ntfs-3g does not read what TheTaaJ wrote"; }
fusermount -u "$M"
rmdir "$M"
rm -f "$file" "$file.before" "$LOG.mkntfs" "$LOG.ntfsfix" "$VOLUME" "$LOG.esp.img" "$LOG.loader"
echo "mnt-ntfs: read and written on a disk laid out as Windows does, its EFI and its encrypted partition left alone - names in any case, an index of several levels, a link, a hard link, a compressed file; a file made, written, moved, removed; a directory made and removed; a hard link removed; a long name renamed by its DOS name; ntfsfix and ntfs-3g agree"
exit 0
