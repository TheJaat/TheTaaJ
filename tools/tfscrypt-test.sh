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
# written is on either disk in the clear. mnt, with no key in /etc/mnt/key,
# says so and mounts nothing.
#
# A second boot: the key in /etc/mnt/key and `trim` in /etc/mnt/options;
# mnt mounts the volume at /mnt, TRIM on, and the shell's tools use it -
# ls, cat, cp, write, mkdir, mv, rm, df, fstrim. Then read back here.
#
# Then the key ring's (tfs-crypt-4), two boots on two CPUs: here the
# key's slot renamed "keyd:disk" (`tfstool rekey` with the same key: the
# master key stays wrapped under it), /etc/mnt/key removed, and the key
# put on the system disk as disk.key. The third boot: mnt waits for the
# key ring, /mnt absent; the ring is made (`keyring unlock < pass`), the
# key taken in (`keyring import seal disk /disk.key`) and the file
# removed; /mnt appears, and is written; a second key file taken away
# by `rm --wipe` (k184-wipe-1), its bytes wiped with it. The fourth: the ring locked at
# the start, mnt waiting, /mnt absent until the passphrase is given;
# then there, with what the third wrote. Read back here; the key file
# nowhere on the system disk.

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
said "\[mnt\] install\.disk holds an encrypted TaajFS volume: no key in /etc/mnt/key, not mounted" "mnt did not say it had no key for the encrypted volume"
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
echo "tfscrypt: an encrypted volume made here, opened on $ARCH with its key (another refused), read and written there; one made there; both read back here, clean, nothing in the clear"

# The second boot (tfs-crypt-3): the same volume mounted at /mnt by mnt,
# the key in /etc/mnt/key and TRIM asked for in /etc/mnt/options, and
# used with the ordinary tools.
"$TFSTOOL" mkdir "$DISK" etc > /dev/null 2>&1
"$TFSTOOL" mkdir "$DISK" etc/mnt > /dev/null 2>&1
"$TFSTOOL" put "$DISK" etc/mnt/key "$KEY" > /dev/null || fail "the key could not be put in /etc/mnt/key"
printf 'trim\n' > "$LOG.options"
"$TFSTOOL" put "$DISK" etc/mnt/options "$LOG.options" > /dev/null || fail "the options could not be put in /etc/mnt/options"
keys() {
    echo "$1" | sed -e 's/ /_/g' -e 's/./& /g' -e 's/_/spc/g' -e 's/\./dot/g' -e 's/\//slash/g'
}
KEYS="$(keys 'ls /mnt') ret ~ $(keys 'cat /mnt/hello.txt') ret ~ $(keys 'cp /mnt/hello.txt /mnt/copy.txt') ret ~ \
$(keys 'write /mnt/viamnt.txt written through mnt') ret ~ $(keys 'mkdir /mnt/newdir') ret ~ $(keys 'mv /mnt/made.txt /mnt/newdir/moved.txt') ret ~ \
$(keys 'rm /mnt/again.txt') ret ~ $(keys 'ls /mnt/newdir') ret ~ $(keys 'cat /mnt/viamnt.txt') ret ~ $(keys 'df /mnt') ret ~ $(keys 'fstrim /mnt') ret ~"
LOG2="$LOG.mnt"
echo "Booting $ARCH with the encrypted volume mounted by mnt (log: $LOG2)..."
if [ "$ARCH" = aarch64 ]; then
    KEYS="$KEYS" QEMU_ARGS="-drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 -drive file=$VOLUME,format=raw,if=none,id=m0,discard=unmap -device virtio-blk-pci,drive=m0" \
        "$HERE/aarch64-boot.sh" "$IMAGE" "$LOG2" 120
else
    DISK="$DISK" SMP=1 KEYS="$KEYS" QEMU_ARGS="-drive file=$VOLUME,format=raw,if=none,id=m0,discard=unmap -device virtio-blk-pci,drive=m0" \
        "$HERE/qemu-boot.sh" "$IMAGE" "$LOG2" 90
fi
said2() {
    grep -aEq "$1" "$LOG2" || fail "through mnt: $2"
}
said2 "\[mnt\] ready: install\.disk's encrypted TaajFS at sectors 0 to [0-9]+, [0-9]+ blocks, TRIM on, key from the file, at /mnt" "mnt did not mount the encrypted volume, TRIM on"
said2 "\[mnt\] install\.disk: opened with /etc/mnt/key, a key kept on the disk in the clear" "mnt did not warn that /etc/mnt/key is in the clear"
said2 ' hello\.txt.?$' "ls /mnt did not list hello.txt"
said2 '^hello from the host, sealed' "cat did not read hello.txt"
said2 ' moved\.txt.?$' "ls /mnt/newdir did not list the moved file"
said2 '^written through mnt' "cat did not read what write wrote"
said2 '% /mnt.?$' "df did not say /mnt's size"
said2 'fstrim: /mnt: [0-9]+ blocks discarded' "fstrim did not trim the encrypted volume with TRIM asked for"
grep -aE 'KERNEL PANIC|CPU EXCEPTION' "$LOG2" && fail "through mnt: something failed"
[ "$("$TFSTOOL" --key-file "$KEY" get "$VOLUME" copy.txt)" = "hello from the host, sealed" ] || fail "through mnt: cp's copy is not on the volume"
[ "$("$TFSTOOL" --key-file "$KEY" get "$VOLUME" viamnt.txt)" = "written through mnt" ] || fail "through mnt: viamnt.txt is not on the volume"
[ "$("$TFSTOOL" --key-file "$KEY" get "$VOLUME" newdir/moved.txt)" = "written by taaj, sealed" ] || fail "through mnt: the moved file is not where mv put it"
"$TFSTOOL" --key-file "$KEY" get "$VOLUME" again.txt > /dev/null 2>&1 && fail "through mnt: again.txt was not removed"
"$TFSTOOL" --key-file "$KEY" fsck "$VOLUME" > "$LOG2.fsck" 2>&1 || { cat "$LOG2.fsck"; fail "through mnt: fsck found the volume damaged"; }
for text in 'written through mnt' 'hello from the host' 'viamnt' 'moved.txt'; do
    grep -aqF "$text" "$VOLUME" && fail "through mnt: \"$text\" is on the disk in the clear"
done
echo "tfscrypt: the encrypted volume mounted at /mnt by mnt with the key in /etc/mnt/key, TRIM on; ls, cat, cp, write, mkdir, mv, rm, df and fstrim on it; read back here, clean, nothing in the clear"

# The key ring's (tfs-crypt-4): the slot renamed for keyd, the key file
# gone from /etc/mnt, the key and a passphrase on the system disk.
"$TFSTOOL" --key-file "$KEY" rekey "$VOLUME" "$KEY" keyd:disk > "$LOG.rekey" 2>&1 || { cat "$LOG.rekey"; fail "the key's slot could not be renamed keyd:disk"; }
"$TFSTOOL" rm "$DISK" etc/mnt/key > /dev/null || fail "/etc/mnt/key could not be removed"
# The first boot's copy too (k184-rest-1): after this the key is in no
# file but /disk.key - and the wipe must leave no copy of either.
"$TFSTOOL" rm "$DISK" tfscrypt.key > /dev/null || fail "/tfscrypt.key could not be removed"
"$TFSTOOL" put "$DISK" disk.key "$KEY" > /dev/null || fail "the key could not be put on the system disk"
# Another key file, for `rm --wipe` (k184-wipe-1), written twice: an
# older copy in blocks freed, which the wipe must reach too.
KEY2="$LOG.key2"
python3 -I -c 'import os, sys; open(sys.argv[1], "wb").write(os.urandom(32))' "$KEY2"
"$TFSTOOL" put "$DISK" other.key "$KEY2" > /dev/null || fail "the second key could not be put on the system disk"
"$TFSTOOL" put "$DISK" other.key "$KEY2" > /dev/null || fail "the second key could not be put on the system disk again"
printf 'tfscrypt-passphrase\n' > "$LOG.pass"
"$TFSTOOL" put "$DISK" pass "$LOG.pass" > /dev/null || fail "the passphrase's file could not be put on the system disk"
rm -f "$LOG.pass"
names() {
    python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"
}
# keyd's and mnt's lines are their own processes', written while the
# shell writes its prompt: one can follow "taaj:/> " on the same line.
PROMPT='(taaj:[^>]*> )?'
# boot LOG STEPS: on two CPUs, the system disk and the volume.
boot() {
    if [ "$ARCH" = aarch64 ]; then
        KEYS="$2" SLOTS=2 QEMU_ARGS="-smp 2 -drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 -drive file=$VOLUME,format=raw,if=none,id=m0,discard=unmap -device virtio-blk-pci,drive=m0${EXTRA:+ -drive file=$EXTRA,format=raw,if=none,id=m1 -device virtio-blk-pci,drive=m1}" \
            "$HERE/aarch64-boot.sh" "$IMAGE" "$1" 240 > /dev/null 2> "$1.err"
    else
        DISK="$DISK" SMP=2 KEYS="$2" QEMU_ARGS="-drive file=$VOLUME,format=raw,if=none,id=m0,discard=unmap -device virtio-blk-pci,drive=m0${EXTRA:+ -drive file=$EXTRA,format=raw,if=none,id=m1 -device virtio-blk-pci,drive=m1}" \
            "$HERE/qemu-boot.sh" "$IMAGE" "$1" 240 > /dev/null 2> "$1.err"
    fi
    tr -d '\r' < "$1" > "$1.text"
}
has() { # has LOG PATTERN WHY
    grep -aEq "$2" "$1.text" || fail "the key ring's: $3"
}
# The first line matching PATTERN in LOG, its number (0 if none).
at() {
    grep -anE "$2" "$1.text" | head -1 | cut -d: -f1 | grep . || echo 0
}
stopped() {
    grep -aEq 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "$1.text" && fail "the key ring's: the kernel stopped"
    grep -aq 'has not answered for' "$1.text" && fail "the key ring's: a service stopped answering"
    grep -aq 'a registration was dropped' "$1.text" && fail "the key ring's: the registry dropped a service's name"
}
WAITING='\[mnt\] install\.disk: an encrypted TaajFS volume whose key is the key ring.s disk: waiting for the key ring'
READY="\\[mnt\\] ready: install\\.disk's encrypted TaajFS at sectors 0 to [0-9]+, [0-9]+ blocks, TRIM on, key keyd's, at /mnt"

# The key's bytes, on the system disk now (k184-rest-1): what the wipe
# after its removal must leave nowhere - this shows the check sees them.
holds_key() {
    python3 -I -c 'import sys; sys.exit(0 if open(sys.argv[2], "rb").read() in open(sys.argv[1], "rb").read() else 1)' "$DISK" "$KEY"
}
holds_key || fail "the key's bytes are not on the system disk before the boot: the wipe's check would prove nothing"
holds_key2() {
    python3 -I -c 'import sys; sys.exit(0 if open(sys.argv[2], "rb").read() in open(sys.argv[1], "rb").read() else 1)' "$DISK" "$KEY2"
}
holds_key2 || fail "the second key's bytes are not on the system disk before the boot"

LOG3="$LOG.keyd"
echo "Booting $ARCH on two CPUs: the key taken into the key ring, its file removed and the free space wiped (log: $LOG3)..."
boot "$LOG3" "see:[shell],ready see:[keyd],ready $(names 'ls /mnt') ret ~ \
$(names 'keyring unlock < pass') ret see~~:keyring:,unlocked $(names 'keyring import seal disk /disk.key') ret ~ $(names 'rm /disk.key') ret ~ \
$(names 'fstrim --wipe /') ret ~ $(names 'rm --wipe /other.key') ret see~~:removal,owed,is,done: \
$(names 'echo 00112233445566778899aabbccddeeff00112233445566778899AABBCCDDEEFF | keyring import seal piped -') ret ~ \
$(names 'echo 0123 | keyring import seal short -') ret ~ $(names 'ls /mnt') ret ~ $(names 'cat /mnt/hello.txt') ret ~ $(names 'write /mnt/keyd.txt sealed by the key ring') ret ~ \
$(names 'cat /mnt/keyd.txt') ret ~ $(names 'echo == end ==') ret ~"
stopped "$LOG3"
has "$LOG3" '^== end ==$' "the third boot's steps did not all run"
has "$LOG3" "$WAITING" "mnt did not wait for the key ring"
has "$LOG3" '^ls: /mnt: ' "/mnt was there before the key was in the ring"
has "$LOG3" '^keyring: unlocked \(a new ring' "the first unlock did not make the ring"
has "$LOG3" '^'"$PROMPT"'\[keyd\] imported disk, a seal key$' "keyd did not take the key in"
has "$LOG3" '^keyring: imported disk, a seal key, from /disk\.key' "keyring import did not say so"
has "$LOG3" "$READY" "mnt did not mount the volume with keyd's key"
has "$LOG3" '^hello from the host, sealed' "the volume's hello.txt was not read through mnt"
has "$LOG3" '^sealed by the key ring' "keyd.txt was not written and read back"
# The removed key file wiped (k184-rest-1): no copy of its bytes left
# anywhere on the system disk, older copies copy-on-write left included.
has "$LOG3" '^fstrim: /: [0-9]+ free blocks written with zeroes' "fstrim --wipe did not wipe the system disk's free space"
! holds_key || fail "the key's bytes are still on the system disk after rm /disk.key and fstrim --wipe"
# rm --wipe (k184-wipe-1), after fstrim's wipe: the removal and the wipe
# owed in one commit, the wipe stepped by the file service, done before
# the poweroff - and no copy of the second key left, its older one too.
has "$LOG3" '^rm: /other\.key: removed; its bytes are being wiped' "rm --wipe did not say it removed and wiped /other.key"
has "$LOG3" "^$PROMPT\[[a-z.]+\] the wipe a key file's removal owed is done: [0-9]+ blocks written with zeroes" "the file service did not finish rm --wipe's wipe"
! holds_key2 || fail "the second key's bytes are still on the system disk after rm --wipe /other.key"
"$TFSTOOL" get "$DISK" other.key > /dev/null 2>&1 && fail "the key ring's: /other.key was not removed"
# A key from standard input, as hex (k184-rest-1): no file at all; and
# one too short refused, nothing kept.
has "$LOG3" '^keyring: imported piped, a seal key, from standard input$' "keyring import NAME - did not take a key piped in as hex"
has "$LOG3" '^keyring: a key is 32 bytes, or 64 hex digits$' "keyring import NAME - did not refuse 4 hex digits"
grep -aq 'imported short' "$LOG3.text" && fail "the key ring's: 4 hex digits were kept as a key"
# /mnt absent, then there: the refused ls before the import, the mount after.
[ "$(at "$LOG3" '^ls: /mnt: ')" -lt "$(at "$LOG3" 'imported disk')" ] || fail "the key ring's: ls /mnt was not refused before the import"
[ "$(at "$LOG3" 'imported disk')" -lt "$(at "$LOG3" "$READY")" ] || fail "the key ring's: mnt mounted before the key was taken in"

LOG4="$LOG.locked"
echo "Booting $ARCH on two CPUs: the ring locked until the passphrase is given (log: $LOG4)..."
boot "$LOG4" "see:[shell],ready see:[keyd],ready $(names 'keyring state') ret ~ $(names 'ls /mnt') ret ~ \
$(names 'keyring unlock < pass') ret see~~:keyring:,unlocked $(names 'rm pass') ret ~ \
$(names 'ls /mnt') ret ~ $(names 'cat /mnt/keyd.txt') ret ~ $(names 'echo == end ==') ret ~"
stopped "$LOG4"
has "$LOG4" '^== end ==$' "the fourth boot's steps did not all run"
has "$LOG4" '^keyring: locked$' "the ring was not locked at the start"
has "$LOG4" "$WAITING" "mnt did not wait for the key ring with it locked"
has "$LOG4" '^ls: /mnt: ' "/mnt was there with the ring locked"
has "$LOG4" '^keyring: unlocked$' "the passphrase did not unlock the ring"
has "$LOG4" "$READY" "mnt did not mount the volume once the ring was unlocked"
has "$LOG4" ' keyd\.txt.?$' "ls /mnt did not list keyd.txt once the ring was unlocked"
has "$LOG4" '^sealed by the key ring' "keyd.txt was not read once the ring was unlocked"
[ "$(at "$LOG4" '^ls: /mnt: ')" -lt "$(at "$LOG4" '^keyring: unlocked$')" ] || fail "the key ring's: ls /mnt was not refused before the unlock"
[ "$(at "$LOG4" '^keyring: unlocked$')" -lt "$(at "$LOG4" "$READY")" ] || fail "the key ring's: mnt mounted before the passphrase was given"
grep -aq 'opened with /etc/mnt/key' "$LOG4.text" && fail "the key ring's: mnt used a key file"

# A volume made on TheTaaJ through keyd (k184-rest-2): mkvol on a blank
# third disk (install.disk.2) - said first, then made, its master key
# wrapped by keyd under the ring's key derived for it (a keyd-volume
# slot) with a recovery key printed once; mnt mounts it at /mnt/disk.2,
# written and read; mkvol will not make one over it. Then, the ring
# locked at the start: mnt waits for it, and mounts after the unlock.
# Here: the recovery key opens it, and nothing is in the clear.
NEW="$LOG.mkvol.img"
rm -f "$NEW"
truncate -s 16M "$NEW" || fail "no blank disk for mkvol"
# The passphrase's file again (the fourth boot removed it).
printf 'tfscrypt-passphrase\n' > "$LOG.pass"
"$TFSTOOL" put "$DISK" pass "$LOG.pass" > /dev/null || fail "the passphrase's file could not be put back on the system disk"
rm -f "$LOG.pass"
LOG5="$LOG.mkvol"
echo "Booting $ARCH on two CPUs: mkvol makes an encrypted volume on a blank disk through keyd (log: $LOG5)..."
EXTRA="$NEW" boot "$LOG5" "see:[shell],ready see:[keyd],ready $(names 'keyring unlock < pass') ret see~~:keyring:,unlocked \
$(names 'mkvol install.disk.2 --erase-target') ret ~ $(names 'mkvol install.disk.2 --encrypt --recovery') ret ~ $(names 'mkvol install.disk.2 --encrypt --recovery --erase-target') ret ~ \
$(names 'ls /mnt') ret ~ $(names 'ls /mnt/disk.2') ret ~ $(names 'write /mnt/disk.2/made.txt made by mkvol and sealed') ret ~ \
$(names 'cat /mnt/disk.2/made.txt') ret ~ $(names 'mkvol install.disk.2 --encrypt --erase-target') ret ~ $(names 'echo == end ==') ret ~"
stopped "$LOG5"
has "$LOG5" '^== end ==$' "the mkvol boot's steps did not all run"
has "$LOG5" '^mkvol: install\.disk\.2 \(16 MiB\) would become an encrypted TaajFS volume, its key keyd.s \(keyd-volume\), with a recovery key, the whole disk; nothing written' "mkvol without --erase-target did not say what it would do"
has "$LOG5" '^mkvol: only an encrypted volume is made \(--encrypt\)' "mkvol made, or did not refuse, a plain volume"
has "$LOG5" '\[keyd\] a keyd-volume slot wrapped for a new volume$' "keyd did not wrap the new volume's key"
has "$LOG5" '^mkvol: install\.disk\.2: the recovery key, shown once and kept nowhere - write it down: [0-9a-f]{64}$' "mkvol did not show the recovery key"
has "$LOG5" '^mkvol: install\.disk\.2: an encrypted TaajFS volume, its key keyd.s \(keyd-volume\), with a recovery key, [0-9]+ blocks' "mkvol did not make the volume"
MOUNTED2="\\[mnt\\] ready: install\\.disk\\.2's encrypted TaajFS at sectors 0 to [0-9]+, [0-9]+ blocks, TRIM [a-z ,]+, key keyd's, at /mnt/disk\\.2"
has "$LOG5" "$MOUNTED2" "mnt did not mount the new volume at /mnt/disk.2 with keyd's key"
has "$LOG5" '^made by mkvol and sealed' "made.txt was not written and read back on /mnt/disk.2"
has "$LOG5" '^mkvol: install\.disk\.2 holds a TaajFS volume already: not made over it' "mkvol made a volume over the one it had made"
grep -aq 'a keyd-volume slot wrapped' "$LOG5.text" && [ "$(grep -ac 'a keyd-volume slot wrapped' "$LOG5.text")" -eq 1 ] || fail "keyd wrapped a volume's key more than once (the dry run or the refusal wrote)"
RECOVERY=$(grep -aoE 'write it down: [0-9a-f]{64}$' "$LOG5.text" | head -1 | cut -d' ' -f4)
grep -aqF "$RECOVERY" "$LOG5" || fail "the recovery key was not read from the log"

LOG6="$LOG.mkvol.locked"
echo "Booting $ARCH on two CPUs: the mkvol volume with the ring locked until the passphrase is given (log: $LOG6)..."
EXTRA="$NEW" boot "$LOG6" "see:[shell],ready see:[keyd],ready $(names 'ls /mnt') ret ~ $(names 'cat /mnt/disk.2/made.txt') ret ~ \
$(names 'keyring unlock < pass') ret see~~:keyring:,unlocked $(names 'rm pass') ret ~ \
$(names 'ls /mnt') ret ~ $(names 'cat /mnt/disk.2/made.txt') ret ~ $(names 'echo == end ==') ret ~"
stopped "$LOG6"
has "$LOG6" '^== end ==$' "the locked mkvol boot's steps did not all run"
has "$LOG6" '\[mnt\] install\.disk\.2: an encrypted TaajFS volume whose key is derived from the key ring \(a keyd-volume slot\): waiting for the key ring \(/mnt/disk\.2 appears' "mnt did not wait for the ring to open the keyd-volume slot"
has "$LOG6" "$MOUNTED2" "mnt did not mount the new volume once the ring was unlocked"
has "$LOG6" '^made by mkvol and sealed' "made.txt was not read once the ring was unlocked"
[ "$(at "$LOG6" '^keyring: unlocked$')" -lt "$(at "$LOG6" "$MOUNTED2")" ] || fail "mnt mounted the keyd-volume volume before the passphrase was given"
[ "$(at "$LOG6" '^made by mkvol and sealed')" -gt "$(at "$LOG6" '^keyring: unlocked$')" ] || fail "made.txt was read before the ring was unlocked"
# Here: the recovery key alone opens the volume (no ring), clean, and
# nothing of it is in the clear.
printf '%s' "$RECOVERY" | python3 -I -c 'import sys; sys.stdout.buffer.write(bytes.fromhex(sys.stdin.read()))' > "$LOG.recovery.key" || fail "the recovery key is not 64 hex digits"
[ "$("$TFSTOOL" --key-file "$LOG.recovery.key" get "$NEW" made.txt)" = "made by mkvol and sealed" ] || fail "the recovery key did not open the mkvol volume on the host"
"$TFSTOOL" --key-file "$LOG.recovery.key" fsck "$NEW" > "$LOG6.fsck" 2>&1 || { cat "$LOG6.fsck"; fail "fsck found the mkvol volume damaged"; }
"$TFSTOOL" --key-file "$KEY" get "$NEW" made.txt > /dev/null 2>&1 && fail "another key (the first volume's) opened the mkvol volume"
grep -aqF 'made by mkvol and sealed' "$NEW" && fail "made.txt is on the mkvol volume in the clear"
rm -f "$NEW" "$LOG.recovery.key"
echo "tfscrypt: mkvol made an encrypted volume through keyd (a keyd-volume slot, a recovery key); mnt mounted it at /mnt/disk.2, written and read, and again after a locked start; mkvol refused to make one over it; the recovery key opened it here, clean, nothing in the clear"

# Here: what the third boot wrote, with the key; clean; the key file and
# the passphrase gone from the system disk, the key kept sealed.
[ "$("$TFSTOOL" --key-file "$KEY" get "$VOLUME" keyd.txt)" = "sealed by the key ring" ] || fail "the key ring's: keyd.txt is not on the volume"
"$TFSTOOL" --key-file "$KEY" fsck "$VOLUME" > "$LOG4.fsck" 2>&1 || { cat "$LOG4.fsck"; fail "the key ring's: fsck found the volume damaged"; }
"$TFSTOOL" get "$DISK" disk.key > /dev/null 2>&1 && fail "the key ring's: /disk.key was not removed"
"$TFSTOOL" get "$DISK" pass > /dev/null 2>&1 && fail "the key ring's: /pass was not removed"
"$TFSTOOL" get "$DISK" var/keys/disk.key > /dev/null 2>&1 || fail "the key ring's: the kept key is not in /var/keys"
# The kept key is sealed: its file does not hold the key's bytes. (The
# blocks /disk.key had are free, not wiped: rm does not wipe.)
"$TFSTOOL" get "$DISK" var/keys/disk.key > "$LOG4.kept" 2>/dev/null
python3 -I -c 'import sys; k = open(sys.argv[1], "rb").read(); d = open(sys.argv[2], "rb").read(); sys.exit(1 if len(k) != 32 or k in d else 0)' "$KEY" "$LOG4.kept" || fail "the key ring's: the kept key's file holds the volume's key in the clear"
rm -f "$LOG4.kept"
grep -aqF 'sealed by the key ring' "$VOLUME" && fail "the key ring's: keyd.txt is on the disk in the clear"
rm -f "$KEY" "$KEY2" "$VOLUME" "$MADE" "$LOG.hello" "$LOG.mkfs" "$LOG.options" "$LOG.rekey"
echo "tfscrypt: the key taken into the key ring (keyd:disk); mnt waited for the ring, /mnt absent until it was unlocked, then mounted with keyd's key - on two CPUs, after the import and after a locked start; read back here, clean, the key kept sealed"
exit 0
