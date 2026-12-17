#!/bin/sh
# shrink-test.sh - a TaajFS volume made smaller while it is mounted (J118,
# shrink-1) on TheTaaJ, on two CPUs: the system disk, grown here by 4 MiB
# and filled so that a file, a snapshot and a clone reach past where it
# will end; `shrinkfs` there moves them below and makes it smaller.
#
#   usage: shrink-test.sh ARCH IMAGE DISK LOG SCRIPTS TFSTOOL
#
# ARCH x86_64 or aarch64; IMAGE the kernel's (the ISO, or AArch64's
# image); DISK the system disk made for this test; LOG where the boot's
# log goes; SCRIPTS kernel64/scripts (qemu-boot.sh, aarch64-boot.sh,
# key-names.py); TFSTOOL the host tool.
#
# Here: the volume grown from OLD blocks to OLD + 1024; a filler as big
# as the free blocks below OLD, less a few; then `high` (2000 lines) -
# which so lies past OLD; the filler removed; a snapshot `before` and a
# clone `trial` of it, with a file of its own. There: `shrinkfs` on /tmp
# (keeps none) and to 100 blocks (does not fit) refused, then to OLD;
# high read, a file written after, the snapshot still listed. Here again:
# the volume OLD blocks, high in the live tree and the snapshot, the
# clone's file, the file written there, fsck clean.
#
# Then an encrypted volume (shrink-2, grow-crypt-1), on a second disk: made here with
# a key whose slot is the key ring's (keyd:disk), filled so that `high`
# lies past where it will end. A second boot, on two CPUs: the key ring
# unlocked, the key taken in, mnt mounts the volume at /mnt; `shrinkfs
# /mnt` by too little for the seal tree to move is refused, then to 4096
# blocks done - high moved below, the seal tree after the new end; high
# read, a file written after. Here: the volume 4096 blocks, high and the
# file as written, fsck clean, refused without the key or with another,
# nothing in the clear.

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
    grep -aEq "$1" "$LOG.text" || fail "$2"
}

names() {
    python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"
}

OLD=$(( $(stat -c %s "$DISK") / 4096 ))
NEW=$(( OLD + 1024 ))
grown=$("$TFSTOOL" grow "$DISK" "$NEW") || fail "tfstool could not grow the disk"
free=$(printf '%s\n' "$grown" | sed -n 's/.* \([0-9][0-9]*\) free$/\1/p')
[ -n "$free" ] || fail "tfstool grow did not say how many are free: $grown"
low=$(( free - 1024 ))
[ "$low" -gt 100 ] || fail "only $low blocks free below $OLD"
head -c $(( (low - 12) * 4096 )) /dev/zero | tr '\0' 'f' > "$LOG.filler"
"$TFSTOOL" put "$DISK" filler "$LOG.filler" > /dev/null || fail "the filler could not be put"
seq 2000 | sed 's/.*/line & of the file past the end/' > "$LOG.high"
"$TFSTOOL" put "$DISK" high "$LOG.high" > /dev/null || fail "high could not be put"
"$TFSTOOL" rm "$DISK" filler > /dev/null || fail "the filler could not be removed"
"$TFSTOOL" snapshot "$DISK" take before > /dev/null || fail "the snapshot could not be taken"
"$TFSTOOL" snapshot "$DISK" clone before trial > /dev/null || fail "the clone could not be made"
printf 'the clone'"'"'s own\n' > "$LOG.own"
"$TFSTOOL" snapshot "$DISK" in trial put own "$LOG.own" > /dev/null || fail "the clone's file could not be put"
rm -f "$LOG.filler"
# Past OLD: shrunk here, on a copy, it must move (a volume shrinks only
# over free blocks without it).
lines=$(wc -l < "$LOG.high")
bytes=$(wc -c < "$LOG.high")
words=$(wc -w < "$LOG.high")

KEYS="see:[shell],ready $(names 'shrinkfs /tmp 10') ret ~ $(names 'shrinkfs 100') ret ~ \
$(names "shrinkfs $OLD") ret ~ $(names 'wc /high') ret ~ $(names 'write /after.txt written after the shrink') ret ~ \
$(names 'cat /after.txt') ret ~ $(names 'snap list') ret ~ $(names 'snap clones') ret ~ $(names 'echo == end ==') ret ~"
echo "Booting $ARCH on two CPUs: shrinkfs over a file, a snapshot and a clone past the new end (log: $LOG)..."
if [ "$ARCH" = aarch64 ]; then
    KEYS="$KEYS" SLOTS=2 QEMU_ARGS="-smp 2 -drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0" \
        "$HERE/aarch64-boot.sh" "$IMAGE" "$LOG" 240 > /dev/null 2> "$LOG.err"
else
    DISK="$DISK" SMP=2 KEYS="$KEYS" "$HERE/qemu-boot.sh" "$IMAGE" "$LOG" 240 > /dev/null 2> "$LOG.err"
fi
tr -d '\r' < "$LOG" > "$LOG.text"
grep -aE 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "$LOG.text" && fail "the kernel stopped"
said '^== end ==$' "the steps did not all run"
said '^shrinkfs: /tmp: this volume is not made smaller' "/tmp was not refused"
said '^shrinkfs: /: what the volume holds does not fit in 100 blocks$' "a shrink too small was not refused"
said "^shrinkfs: /: $NEW -> $OLD blocks\$" "shrinkfs did not make the volume $OLD blocks"
said "\\[fs\\] the volume shrunk: $NEW -> $OLD blocks" "fs did not say it shrank"
said "^/high: $lines lines, $words words, $bytes bytes\$" "high did not read whole after the shrink"
said '^written after the shrink$' "a file written after the shrink did not read back"
said '^snap: 1 snapshots$' "the snapshot was not kept"
said '^snap: 1 clones$' "the clone was not kept"

# Here: the volume as TheTaaJ left it.
"$TFSTOOL" fsck "$DISK" > "$LOG.fsck" 2>&1 || { cat "$LOG.fsck"; fail "fsck found the disk damaged"; }
"$TFSTOOL" dump "$DISK" > "$LOG.dump" 2>&1 || fail "tfstool could not dump the disk"
live=$(sed -n 's/^live: slot \([AB]\),.*/\1/p' "$LOG.dump")
total=$(sed -n "s/^  slot $live: .*total \([0-9][0-9]*\)\$/\1/p" "$LOG.dump")
[ "$total" = "$OLD" ] || fail "the volume is ${total:-?} blocks, not $OLD"
"$TFSTOOL" get "$DISK" high | cmp -s - "$LOG.high" || fail "high on the disk is not what was put"
"$TFSTOOL" snapshot "$DISK" get before high | cmp -s - "$LOG.high" || fail "the snapshot's high is not what was put"
[ "$("$TFSTOOL" snapshot "$DISK" in trial get own)" = "the clone's own" ] || fail "the clone's own file is not there"
[ "$("$TFSTOOL" get "$DISK" after.txt)" = "written after the shrink" ] || fail "after.txt is not on the disk"
rm -f "$LOG.own"
echo "shrink: on $ARCH, two CPUs - $NEW -> $OLD blocks online, a file, a snapshot and a clone moved from past the end; refused on /tmp and when too small; read back here, clean"

# The encrypted volume (shrink-2).
KEY="$LOG.key"
VOLUME="$LOG.crypt.img"
LOG2="$LOG.crypt"
rm -f "$KEY" "$VOLUME"
head -c 32 /dev/urandom > "$KEY" || fail "no key file"
made=$("$TFSTOOL" --key-file "$KEY" mkfs "$VOLUME" 8192 --encrypt=keyd:disk) || fail "tfstool could not make the encrypted volume"
TOTAL=$(printf '%s\n' "$made" | sed -n 's/.*encrypted: \([0-9][0-9]*\) for the volume.*/\1/p')
[ -n "$TOTAL" ] || fail "tfstool mkfs did not say the volume's size: $made"
head -c $(( 6000 * 4096 )) /dev/zero | tr '\0' 'f' > "$LOG.filler"
"$TFSTOOL" --key-file "$KEY" put "$VOLUME" filler "$LOG.filler" > /dev/null || fail "the filler could not be put on the encrypted volume"
"$TFSTOOL" --key-file "$KEY" put "$VOLUME" high "$LOG.high" > /dev/null || fail "high could not be put on the encrypted volume"
"$TFSTOOL" --key-file "$KEY" rm "$VOLUME" filler > /dev/null || fail "the filler could not be removed from the encrypted volume"
rm -f "$LOG.filler"
"$TFSTOOL" put "$DISK" disk.key "$KEY" > /dev/null || fail "the key could not be put on the system disk"
printf 'shrink-passphrase\n' > "$LOG.pass"
"$TFSTOOL" put "$DISK" pass "$LOG.pass" > /dev/null || fail "the passphrase's file could not be put on the system disk"
rm -f "$LOG.pass"
SMALL=4096
NEAR=$(( TOTAL - 20 ))
# Grown back by too little for the new seal tree to lie past the old
# one (grow-crypt-1); then as far as the disk holds: TOTAL again.
LITTLE=$(( SMALL + 10 ))
KEYS="see:[shell],ready see:[keyd],ready $(names 'keyring unlock < pass') ret see~~:keyring:,unlocked \
$(names 'keyring import seal disk /disk.key') ret see~~:keyd's $(names 'rm /disk.key') ret ~ \
$(names "shrinkfs /mnt $NEAR") ret ~ $(names "shrinkfs /mnt $SMALL") ret ~ $(names 'wc /mnt/high') ret ~ \
$(names 'write /mnt/after.txt written after the encrypted shrink') ret ~ $(names 'cat /mnt/after.txt') ret ~ \
$(names "growfs /mnt $LITTLE") ret ~ $(names 'growfs /mnt') ret ~ $(names 'wc /mnt/high') ret ~ \
$(names 'write /mnt/grown.txt written after the encrypted grow') ret ~ $(names 'cat /mnt/grown.txt') ret ~ $(names 'echo == end ==') ret ~"
echo "Booting $ARCH on two CPUs: shrinkfs on an encrypted volume mounted with the key ring's key (log: $LOG2)..."
if [ "$ARCH" = aarch64 ]; then
    KEYS="$KEYS" SLOTS=2 QEMU_ARGS="-smp 2 -drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 -drive file=$VOLUME,format=raw,if=none,id=m0 -device virtio-blk-pci,drive=m0" \
        "$HERE/aarch64-boot.sh" "$IMAGE" "$LOG2" 240 > /dev/null 2> "$LOG2.err"
else
    DISK="$DISK" SMP=2 KEYS="$KEYS" QEMU_ARGS="-drive file=$VOLUME,format=raw,if=none,id=m0 -device virtio-blk-pci,drive=m0" \
        "$HERE/qemu-boot.sh" "$IMAGE" "$LOG2" 240 > /dev/null 2> "$LOG2.err"
fi
tr -d '\r' < "$LOG2" > "$LOG2.text"
said2() {
    grep -aEq "$1" "$LOG2.text" || fail "encrypted: $2"
}
grep -aE 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "$LOG2.text" && fail "encrypted: the kernel stopped"
said2 '^== end ==$' "the steps did not all run"
said2 "\\[mnt\\] ready: install\\.disk's encrypted TaajFS at sectors 0 to [0-9]+, $TOTAL blocks, TRIM off, key keyd's, at /mnt" "mnt did not mount the encrypted volume with keyd's key"
said2 "^shrinkfs: /mnt: $NEAR blocks is not smaller than the volume \\(encrypted: not by enough" "a shrink by too little for the seal tree was not refused"
said2 "^shrinkfs: /mnt: $TOTAL -> $SMALL blocks\$" "shrinkfs did not make the encrypted volume $SMALL blocks"
said2 "\\[mnt\\] the volume shrunk: $TOTAL -> $SMALL blocks" "mnt did not say it shrank"
said2 "^/mnt/high: $lines lines, $words words, $bytes bytes\$" "high did not read whole after the shrink"
said2 '^written after the encrypted shrink$' "a file written after the shrink did not read back"
said2 "^growfs: /mnt: $LITTLE blocks is not bigger than the volume \\(encrypted: not by enough" "a grow by too little for the seal tree was not refused"
said2 "^growfs: /mnt: $SMALL -> $TOTAL blocks\$" "growfs did not make the encrypted volume $TOTAL blocks again"
said2 "\\[mnt\\] the volume grown: $SMALL -> $TOTAL blocks" "mnt did not say it grew"
said2 '^written after the encrypted grow$' "a file written after the grow did not read back"
[ "$(grep -ac "^/mnt/high: $lines lines, $words words, $bytes bytes\$" "$LOG2.text")" -ge 2 ] || fail "encrypted: high did not read whole after the grow"

# Here: the volume as TheTaaJ left it, with its key.
"$TFSTOOL" --key-file "$KEY" fsck "$VOLUME" > "$LOG2.fsck" 2>&1 || { cat "$LOG2.fsck"; fail "encrypted: fsck found the volume damaged"; }
"$TFSTOOL" --key-file "$KEY" dump "$VOLUME" > "$LOG2.dump" 2>&1 || fail "encrypted: tfstool could not dump the volume"
live=$(sed -n 's/^live: slot \([AB]\),.*/\1/p' "$LOG2.dump")
total=$(sed -n "s/^  slot $live: .*total \([0-9][0-9]*\)\$/\1/p" "$LOG2.dump")
[ "$total" = "$TOTAL" ] || fail "encrypted: the volume is ${total:-?} blocks, not $TOTAL (shrunk to $SMALL, then grown)"
"$TFSTOOL" --key-file "$KEY" get "$VOLUME" high | cmp -s - "$LOG.high" || fail "encrypted: high on the volume is not what was put"
[ "$("$TFSTOOL" --key-file "$KEY" get "$VOLUME" after.txt)" = "written after the encrypted shrink" ] || fail "encrypted: after.txt is not on the volume"
[ "$("$TFSTOOL" --key-file "$KEY" get "$VOLUME" grown.txt)" = "written after the encrypted grow" ] || fail "encrypted: grown.txt is not on the volume"
"$TFSTOOL" ls "$VOLUME" 2>&1 | grep -q 'is encrypted' || fail "encrypted: tfstool read the volume without its key"
head -c 32 /dev/urandom > "$KEY.other"
"$TFSTOOL" --key-file "$KEY.other" ls "$VOLUME" 2>&1 | grep -q 'opens none of the volume' || fail "encrypted: another key was not refused after the shrink"
for text in 'written after the encrypted' 'of the file past the end' 'after.txt' 'grown.txt'; do
    grep -aqF "$text" "$VOLUME" && fail "encrypted: \"$text\" is on the disk in the clear"
done
rm -f "$LOG.high" "$KEY" "$KEY.other" "$VOLUME"
echo "shrink: on $ARCH, two CPUs - an encrypted volume mounted with the key ring's key, $TOTAL -> $SMALL -> $TOTAL blocks online, its seal tree moved each way; refused by too little each way; read back here with its key, clean, another refused, nothing in the clear"
exit 0
