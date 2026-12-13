#!/bin/sh
# tfscrypt-test.sh - an encrypted TaajFS volume (K184, version 21) made
# on this host, opened, read and written on TheTaaJ, and read back here.
#
#   usage: tfscrypt-test.sh ARCH IMAGE DISK LOG SCRIPTS TFSTOOL
#
# ARCH x86_64 or aarch64; IMAGE the kernel's (the ISO, or AArch64's
# image); DISK the system disk made for this test; LOG where the boot's
# log goes; SCRIPTS kernel64/scripts (qemu-boot.sh, aarch64-boot.sh);
# TFSTOOL the host tool.
#
# Here: a key file of 32 random bytes; `tfstool --key-file KEY mkfs
# --encrypt` a volume of 32 MiB on a second disk, hello.txt put on it;
# the key file put on the system disk as tfscrypt.key. On TheTaaJ:
#
#   tfscrypt /tfscrypt.key    another key refused; the volume mounted
#                             with this one, hello.txt read, made.txt, dir
#                             and dir/big.bin written; mounted again and
#                             all of it read back; then a volume made on a
#                             third disk, blank (mkfs on TheTaaJ), written
#                             and read back (user/src/bin/tfscrypt.rs)
#
# Then here, with the key: tfstool reads made.txt and again.txt as
# written there, and from-taaj.txt on the volume made there; fsck finds
# both clean; without the key, tfstool refuses them; and none of what was
# written is on either disk in the clear.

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

said() {
    grep -aEq "$1" "$LOG" || fail "$2"
}

KEY="$LOG.key"
VOLUME="$LOG.volume.img"
MADE="$LOG.made.img"
rm -f "$KEY" "$VOLUME" "$MADE"
truncate -s 16M "$MADE" || fail "no third disk"
head -c 32 /dev/urandom > "$KEY" || fail "no key file"
"$TFSTOOL" --key-file "$KEY" mkfs "$VOLUME" 8192 --encrypt > "$LOG.mkfs" 2>&1 || { cat "$LOG.mkfs"; fail "tfstool could not make the encrypted volume"; }
printf 'hello from the host, sealed\n' > "$LOG.hello"
"$TFSTOOL" --key-file "$KEY" put "$VOLUME" hello.txt "$LOG.hello" > /dev/null || fail "tfstool could not put hello.txt"
"$TFSTOOL" put "$DISK" tfscrypt.key "$KEY" > /dev/null || fail "the key file could not be put on the system disk"

KEYS="$(echo 'tfscrypt /tfscrypt.key' | sed -e 's/ /_/g' -e 's/./& /g' -e 's/_/spc/g' -e 's/\./dot/g' -e 's/\//slash/g') ret see:every,check,held"
echo "Booting $ARCH with an encrypted volume on a second disk (log: $LOG)..."
if [ "$ARCH" = aarch64 ]; then
    KEYS="$KEYS" QEMU_ARGS="-drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 -drive file=$VOLUME,format=raw,if=none,id=m0 -device virtio-blk-pci,drive=m0 -drive file=$MADE,format=raw,if=none,id=m1 -device virtio-blk-pci,drive=m1" \
        "$HERE/aarch64-boot.sh" "$IMAGE" "$LOG" 120
else
    DISK="$DISK" SMP=1 KEYS="$KEYS" QEMU_ARGS="-drive file=$VOLUME,format=raw,if=none,id=m0 -device virtio-blk-pci,drive=m0 -drive file=$MADE,format=raw,if=none,id=m1 -device virtio-blk-pci,drive=m1" \
        "$HERE/qemu-boot.sh" "$IMAGE" "$LOG" 90
fi

said '\[tfscrypt\] another key refused: it opens none of the key slots \(key-file\)' "another key was not refused"
said '\[tfscrypt\] mounted: version 21, ' "the volume was not mounted with its key"
said '\[tfscrypt\] hello\.txt: hello from the host, sealed' "hello.txt was not read"
said '\[tfscrypt\] made here: [0-9]+ blocks, encrypted, read back' "the volume made on TheTaaJ was not read back there"
said '\[tfscrypt\] every check held' "tfscrypt did not pass"
grep -aE '\[tfscrypt\] FAILED|KERNEL PANIC|CPU EXCEPTION' "$LOG" && fail "something failed"

# Read back here: with the key, what TheTaaJ wrote; clean.
[ "$("$TFSTOOL" --key-file "$KEY" get "$VOLUME" made.txt)" = "written by taaj, sealed" ] || fail "made.txt is not on the volume as written"
[ "$("$TFSTOOL" --key-file "$KEY" get "$VOLUME" again.txt)" = "the second mount" ] || fail "again.txt is not on the volume as written"
"$TFSTOOL" --key-file "$KEY" ls "$VOLUME" dir 2>/dev/null | grep -q ' big\.bin  *300000$' || fail "dir/big.bin is not on the volume"
"$TFSTOOL" --key-file "$KEY" fsck "$VOLUME" > "$LOG.fsck" 2>&1 || { cat "$LOG.fsck"; fail "fsck found the encrypted volume damaged"; }
# The volume made on TheTaaJ: read here with the same key, clean.
[ "$("$TFSTOOL" --key-file "$KEY" get "$MADE" from-taaj.txt)" = "made and sealed on TheTaaJ" ] || fail "from-taaj.txt is not on the volume made on TheTaaJ"
"$TFSTOOL" --key-file "$KEY" fsck "$MADE" > "$LOG.fsck2" 2>&1 || { cat "$LOG.fsck2"; fail "fsck found the volume made on TheTaaJ damaged"; }
# Without the key: refused, saying so.
"$TFSTOOL" ls "$VOLUME" 2>&1 | grep -q 'is encrypted' || fail "tfstool read the volume without its key"
"$TFSTOOL" ls "$MADE" 2>&1 | grep -q 'is encrypted' || fail "tfstool read the volume made on TheTaaJ without its key"
# None of it in the clear.
for text in 'written by taaj' 'the second mount' 'hello from the host' 'made.txt' 'big.bin'; do
    grep -aqF "$text" "$VOLUME" && fail "\"$text\" is on the disk in the clear"
done
for text in 'made and sealed' 'from-taaj'; do
    grep -aqF "$text" "$MADE" && fail "\"$text\" is on the disk made on TheTaaJ in the clear"
done
rm -f "$KEY" "$VOLUME" "$MADE" "$LOG.hello" "$LOG.mkfs"
echo "tfscrypt: an encrypted volume made here, opened on $ARCH with its key (another refused), read and written there; one made there; both read back here, clean, nothing in the clear"
exit 0
