#!/bin/sh
# snapshot-test.sh - snapshots, a writable clone and a roll back (J114,
# snap-2) on TheTaaJ, on two CPUs: a plain TaajFS volume and an
# encrypted one (K184), each made on this host, changed and rolled back
# there, and read back here.
#
#   usage: snapshot-test.sh ARCH IMAGE DISK LOG SCRIPTS TFSTOOL
#
# ARCH x86_64 or aarch64; IMAGE the kernel's (the ISO, or AArch64's
# image); DISK the system disk made for this test; LOG where the boot's
# log goes; SCRIPTS kernel64/scripts (qemu-boot.sh, aarch64-boot.sh,
# key-names.py); TFSTOOL the host tool.
#
# Here: two volumes of 16 MiB, each with app.cfg saying "version 1" -
# one plain, one `mkfs --encrypt` with a key file put on the system disk
# as snap.key. There: `snapcheck /snap.key` takes a snapshot of each, an
# update over it, a writable clone of the snapshot written in, and rolls
# back, the update kept as a snapshot named by the time; mounted again,
# all of it is as it should be and the check finds both clean
# (user/src/bin/snapcheck.rs). Here again: app.cfg is version 1, the kept
# snapshot holds the update, the clone what was written in it, fsck finds
# both clean, and the encrypted one shows none of it in the clear.
# Then `snapcheck service` (j114-rest-1) does it through the file service
# on the system disk: a clone written in at /.clones/NAME, watches told of
# the roll back and of the clone made and deleted, the times kept.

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

KEY="$LOG.key"
PLAIN="$LOG.plain.img"
SEALED="$LOG.sealed.img"
rm -f "$KEY" "$PLAIN" "$SEALED"
head -c 32 /dev/urandom > "$KEY" || fail "no key file"
printf 'version 1\n' > "$LOG.cfg"
"$TFSTOOL" mkfs "$PLAIN" 4096 > /dev/null || fail "tfstool could not make the plain volume"
"$TFSTOOL" --key-file "$KEY" mkfs "$SEALED" 4096 --encrypt > /dev/null || fail "tfstool could not make the encrypted volume"
"$TFSTOOL" put "$PLAIN" app.cfg "$LOG.cfg" > /dev/null || fail "app.cfg could not be put on the plain volume"
"$TFSTOOL" --key-file "$KEY" put "$SEALED" app.cfg "$LOG.cfg" > /dev/null || fail "app.cfg could not be put on the encrypted volume"
"$TFSTOOL" put "$DISK" snap.key "$KEY" > /dev/null || fail "the key file could not be put on the system disk"

KEYS="see:[shell],ready $(python3 -I "$HERE/key-names.py" 'snapcheck /snap.key') ret see~~:[snapcheck],every,check,held \
$(python3 -I "$HERE/key-names.py" 'snapcheck service') ret see~~:svc-before,taken,at"
echo "Booting $ARCH on two CPUs: a snapshot, an update, a clone and a roll back on two volumes (log: $LOG)..."
if [ "$ARCH" = aarch64 ]; then
    KEYS="$KEYS" SLOTS=2 QEMU_ARGS="-smp 2 -drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0 -drive file=$PLAIN,format=raw,if=none,id=m0 -device virtio-blk-pci,drive=m0 -drive file=$SEALED,format=raw,if=none,id=m1 -device virtio-blk-pci,drive=m1" \
        "$HERE/aarch64-boot.sh" "$IMAGE" "$LOG" 180 > /dev/null 2> "$LOG.err"
else
    DISK="$DISK" SMP=2 KEYS="$KEYS" QEMU_ARGS="-drive file=$PLAIN,format=raw,if=none,id=m0 -device virtio-blk-pci,drive=m0 -drive file=$SEALED,format=raw,if=none,id=m1 -device virtio-blk-pci,drive=m1" \
        "$HERE/qemu-boot.sh" "$IMAGE" "$LOG" 180 > /dev/null 2> "$LOG.err"
fi
tr -d '\r' < "$LOG" > "$LOG.text"

grep -aE 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED|\[snapcheck\] FAILED' "$LOG.text" && fail "something failed"
said '\[snapcheck\] plain: a snapshot, an update, a clone written in, rolled back; the update kept as rolled-back-[0-9]+' "the plain volume was not rolled back"
said '\[snapcheck\] plain: mounted again, rolled back, the kept tree and the clone as left, clean' "the plain volume was not as it should be after the roll back"
said '\[snapcheck\] encrypted: a snapshot, an update, a clone written in, rolled back; the update kept as rolled-back-[0-9]+' "the encrypted volume was not rolled back"
said '\[snapcheck\] encrypted: mounted again, rolled back, the kept tree and the clone as left, clean, [0-9]+ seal-tree pieces sound' "the encrypted volume was not as it should be after the roll back"
said '\[snapcheck\] every check held' "snapcheck did not pass"
said '\[snapcheck\] service: a clone written in at /\.clones/svc-trial, the live tree untouched; the first write took [0-9]+ ms' "a clone was not written in through the file service"
said '\[snapcheck\] service: rolled back; /snapw heard \[Removed\("new"\), Changed\("a"\), Made\("b"\)\], /snapw/a heard \[Changed\]' "the watches were not told of the roll back"
said '\[snapcheck\] service: /\.clones heard the clone made and deleted; svc-before taken at [0-9]+ s; every check held' "snapcheck service did not pass"

# Here: each volume as TheTaaJ left it. A snapshot's time (j114-rest-1),
# as tfstool says it.
TAKEN='taken [0-9]{4}-[0-9]{2}-[0-9]{2} [0-9]{2}:[0-9]{2}:[0-9]{2} UTC'
for volume in plain sealed; do
    if [ $volume = plain ]; then IMG=$PLAIN; K=""; else IMG=$SEALED; K="--key-file $KEY"; fi
    # shellcheck disable=SC2086
    [ "$("$TFSTOOL" $K get "$IMG" app.cfg)" = "version 1" ] || fail "$volume: app.cfg is not version 1 after the roll back"
    # shellcheck disable=SC2086
    "$TFSTOOL" $K get "$IMG" update.bin > /dev/null 2>&1 && fail "$volume: update.bin is still in the live tree"
    # shellcheck disable=SC2086
    kept=$("$TFSTOOL" $K snapshot "$IMG" list | sed -n 's/^  \(rolled-back-[0-9-]*\)  taken .*$/\1/p')
    [ -n "$kept" ] || fail "$volume: no snapshot named by the roll back's time"
    # shellcheck disable=SC2086
    "$TFSTOOL" $K snapshot "$IMG" list | grep -Eq "^  before-update  $TAKEN\$" || fail "$volume: the snapshot before-update is gone, or says no time"
    # shellcheck disable=SC2086
    "$TFSTOOL" $K snapshot "$IMG" clones | grep -Eq "^  trial  made [0-9]{4}-" || fail "$volume: the clone trial says no time"
    # shellcheck disable=SC2086
    [ "$("$TFSTOOL" $K snapshot "$IMG" get "$kept" app.cfg)" = "version 2, which does not start" ] || fail "$volume: the kept snapshot does not hold the update"
    # shellcheck disable=SC2086
    [ "$("$TFSTOOL" $K snapshot "$IMG" get "$kept" update.bin | wc -c)" -eq 200000 ] || fail "$volume: the kept snapshot's update.bin is not 200000 bytes"
    # shellcheck disable=SC2086
    [ "$("$TFSTOOL" $K snapshot "$IMG" in trial get trial.txt)" = "tried in the clone" ] || fail "$volume: the clone does not hold trial.txt"
    # shellcheck disable=SC2086
    [ "$("$TFSTOOL" $K snapshot "$IMG" in trial get app.cfg)" = "version 1, patched in the clone" ] || fail "$volume: the clone's app.cfg is not its own"
    # shellcheck disable=SC2086
    "$TFSTOOL" $K fsck "$IMG" > "$LOG.$volume.fsck" 2>&1 || { cat "$LOG.$volume.fsck"; fail "$volume: fsck found the volume damaged"; }
done
for text in 'version 2, which does not start' 'tried in the clone' 'patched in the clone'; do
    grep -aqF "$text" "$SEALED" && fail "encrypted: \"$text\" is on the disk in the clear"
done
rm -f "$KEY" "$PLAIN" "$SEALED" "$LOG.cfg"
echo "snapshot: on $ARCH, two CPUs - a snapshot, an update, a clone written in and a roll back keeping the update, on a plain and an encrypted volume; read back here, clean, nothing in the clear"

# The second boot (snap-3): the same through the file service, with the
# `snap` command, on the system disk fs serves - a snapshot, a bad
# change, a clone, a roll back; refused on the channel for reading, and
# on /tmp, which keeps none.
LOG2="$LOG.snap"
names() {
    python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"
}
KEYS="see:[shell],ready $(names 'write /app.cfg version 1') ret ~ $(names 'snap take before-update') ret ~ $(names 'snap list') ret ~ \
$(names 'write /app.cfg version 2 broken') ret ~ $(names 'write /bad.txt left by the bad change') ret ~ \
$(names 'snap clone before-update trial') ret ~ $(names 'snap clone before-update keep') ret ~ $(names 'snap clones') ret ~ \
$(names 'write /.clones/trial/app.cfg version 1 patched in the clone') ret ~ $(names 'cat /.clones/trial/app.cfg') ret ~ \
$(names 'write /.clones/keep/kept.txt kept on the machine') ret ~ $(names 'cat /app.cfg') ret ~ $(names 'ls /.clones') ret ~ \
$(names 'mkdir /.clones/sneaky') ret ~ \
$(names 'snap --reader take sneaky') ret ~ $(names 'snap -v /tmp list') ret ~ $(names 'snap take a/b') ret ~ \
$(names 'snap rollback before-update') ret ~ $(names 'cat /app.cfg') ret ~ $(names 'ls /bad.txt') ret ~ $(names 'snap list') ret ~ \
$(names 'snap delete-clone trial') ret ~ $(names 'snap clones') ret ~ $(names 'echo == end ==') ret ~"
echo "Booting $ARCH on two CPUs: snap through the file service on the system disk (log: $LOG2)..."
if [ "$ARCH" = aarch64 ]; then
    KEYS="$KEYS" SLOTS=2 QEMU_ARGS="-smp 2 -drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0" \
        "$HERE/aarch64-boot.sh" "$IMAGE" "$LOG2" 180 > /dev/null 2> "$LOG2.err"
else
    DISK="$DISK" SMP=2 KEYS="$KEYS" "$HERE/qemu-boot.sh" "$IMAGE" "$LOG2" 180 > /dev/null 2> "$LOG2.err"
fi
tr -d '\r' < "$LOG2" > "$LOG2.text"
said2() {
    grep -aEq "$1" "$LOG2.text" || fail "through snap: $2"
}
grep -aE 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "$LOG2.text" && fail "through snap: the kernel stopped"
said2 '^== end ==$' "the steps did not all run"
said2 '^snap: before-update taken$' "snap take did not take the snapshot"
said2 '^snap: 1 snapshots$' "snap list did not list the one snapshot"
said2 "^  before-update  $TAKEN\$" "snap list did not say when before-update was taken"
said2 '^snap: trial is a writable clone of before-update$' "snap clone did not make the clone"
said2 '^  keep  made [0-9]{4}-[0-9]{2}-[0-9]{2} [0-9:]{8} UTC$' "snap clones did not say when keep was made"
said2 '^snap: 2 clones$' "snap clones did not list both clones"
said2 '^version 1 patched in the clone$' "the clone's app.cfg was not written on the machine"
said2 '^version 2 broken$' "the live app.cfg changed with the clone's"
said2 '^mkdir: /\.clones/sneaky: ' "a clone was made by its path"
said2 '^snap: /: refused: only the channel that may change files may ask' "the channel for reading was not refused"
said2 '^snap: /tmp: this volume keeps no snapshots' "/tmp did not say it keeps none"
said2 '^snap: /: not a name a snapshot may have$' "a bad name was not refused"
said2 '^snap: rolled back to before-update; what was there is the snapshot rolled-back-[0-9]+$' "snap rollback did not roll back, keeping the tree"
said2 '\[fs\] rolled back to the snapshot before-update; the tree before kept as rolled-back-[0-9]+' "fs did not say it rolled back"
said2 '^version 1$' "/app.cfg was not version 1 after the roll back"
said2 '^ls: /bad\.txt: ' "/bad.txt was still there after the roll back"
said2 '^snap: 2 snapshots$' "snap list did not list the kept tree"
said2 '^snap: the clone trial deleted$' "snap delete-clone did not delete the clone"
said2 '^snap: 1 clones$' "the deleted clone was still listed, or keep was not"
# Here: the system disk as TheTaaJ left it.
[ "$("$TFSTOOL" get "$DISK" app.cfg)" = "version 1" ] || fail "through snap: app.cfg on the disk is not version 1"
"$TFSTOOL" get "$DISK" bad.txt > /dev/null 2>&1 && fail "through snap: bad.txt is on the disk"
kept=$("$TFSTOOL" snapshot "$DISK" list | sed -n 's/^  \(rolled-back-[0-9-]*\)  taken .*$/\1/p')
[ -n "$kept" ] || fail "through snap: no kept snapshot on the disk"
[ "$("$TFSTOOL" snapshot "$DISK" get "$kept" app.cfg)" = "version 2 broken" ] || fail "through snap: the kept snapshot does not hold the bad change"
[ "$("$TFSTOOL" snapshot "$DISK" get "$kept" bad.txt)" = "left by the bad change" ] || fail "through snap: the kept snapshot does not hold bad.txt"
"$TFSTOOL" snapshot "$DISK" clones | grep -q '^  1 clones$' || fail "through snap: not one clone left on the disk"
[ "$("$TFSTOOL" snapshot "$DISK" in keep get kept.txt)" = "kept on the machine" ] || fail "through snap: the clone keep does not hold what was written in it on the machine"
"$TFSTOOL" snapshot "$DISK" in keep get trial.txt > /dev/null 2>&1 && fail "through snap: the clone keep holds another's file"
"$TFSTOOL" get "$DISK" kept.txt > /dev/null 2>&1 && fail "through snap: the clone's file is in the live tree"
"$TFSTOOL" snapshot "$DISK" list | grep -Eq "^  before-update  $TAKEN\$" || fail "through snap: before-update says no time on the disk"
"$TFSTOOL" fsck "$DISK" > "$LOG2.fsck" 2>&1 || { cat "$LOG2.fsck"; fail "through snap: fsck found the system disk damaged"; }
echo "snapshot: through snap on $ARCH, two CPUs - taken (its time shown), a bad change, cloned and a clone written in at /.clones, refused on the channel for reading and on /tmp, rolled back keeping the bad tree; the disk read back here, clean"
exit 0
