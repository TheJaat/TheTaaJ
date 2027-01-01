#!/bin/sh
# crypt-restart-test.sh - the system disk's key kept across a restart of
# the file service (TheTaaJ K109, k109key-1): a disk encrypted for its
# users, unlocked once at the log-in, stays open when fs is started
# again, and is locked again only when the machine stops.
#
#   usage: crypt-restart-test.sh ARCH IMAGE DISK LOG SCRIPTS TFSTOOL
#
# ARCH x86_64 or aarch64; IMAGE the kernel's (the ISO, or AArch64's
# image); DISK a test disk made with `mkfs --encrypt=users` as ann's (her
# slot the first, no user list); LOG where the boots' logs go; SCRIPTS
# kernel64/scripts (qemu-boot.sh, aarch64-boot.sh, key-names.py);
# TFSTOOL the host's tfstool, with TFSTOOL_USER and TFSTOOL_PASSWORD_FILE
# set to open the disk as ann.
#
#   first   the disk locked; ann's password unlocks it (one log-in, one
#           Argon2id run). A file read and one written; `service restart
#           fs`: fs opens the disk again with the key kept in its hold,
#           no log-in asked, the files read and another written; then
#           `service kill fs` (a crash): the same. poweroff.
#   second  the hold is gone with the machine: the disk locked again at
#           the start, nothing opened with a key, a wrong password
#           refused and ann's unlocking it; what was written after each
#           restart is there.
#   host    fsck with ann's password: the disk clean; what was written
#           read back; no password in any log. Then fsck's repair of the
#           slot block (k109-repair-1): a slot for bob (so the older
#           superblock names a copy of its own), that older copy damaged,
#           found by fsck with no key and with ann's password, repaired
#           with ann's password, then clean with no key and with it.
#   third   the repaired disk on TheTaaJ: ann's password unlocks it, and
#           the files are there.

set -u
ARCH=$1
IMAGE=$2
DISK=$3
LOG=$4
HERE=$5
TFSTOOL=$6

fail() {
    echo "FAIL: $1"
    exit 1
}
text() { tr -d '\r' < "$1"; }
has() { # has LOG PATTERN WHY
    text "$1" | grep -aEq -- "$2" || fail "$1: $3"
}
hasnt() { # hasnt LOG PATTERN WHY
    text "$1" | grep -aEq -- "$2" && fail "$1: $3"
    return 0
}
count() { # count LOG PATTERN
    text "$1" | grep -aEc -- "$2"
}
keys() { python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"; }
line() { echo "$(keys "$1") ret ~"; }

[ -f "$DISK" ] || fail "no test disk at $DISK"

# What waits for a line said after the last key: on the PC, "next~~"
# (ninety seconds); at AArch64's serial port "see~~" counts from the
# last Enter, which is the same here (serial-type.py has no "next~~").
if [ "$ARCH" = aarch64 ]; then
    LONG=see~~
else
    LONG=next~~
fi
# boot LOG SECONDS KEYS
boot() {
    if [ "$ARCH" = aarch64 ]; then
        KEYS="$3" QEMU_ARGS="-drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0" \
            "$HERE/aarch64-boot.sh" "$IMAGE" "$1" "$2" > /dev/null 2> "$1.err"
    else
        DISK="$DISK" KEYS="$3" SMP=2 "$HERE/qemu-boot.sh" "$IMAGE" "$1" "$2" > /dev/null 2> "$1.err"
    fi
}
ANN=sesame-ann-7
pw() { echo "$LONG:$1 $(keys "$2") ret"; }
# Typed to the disk's question: NAME, then the password.
unlock() { echo "$LONG:[login],the,disk,is,locked $(keys "$1") ret $(pw [login],asking,for,the,password "$2")"; }
AGAIN="$LONG:[fs],the,disk,opened,again"

echo "Booting $ARCH twice on one encrypted disk, fs restarted and killed in the first (logs: $LOG.first, .second)..."
boot "$LOG.first" 400 "$(unlock ann $ANN) $LONG:ready,-,type,a,command \
$(line 'cat /welcome') $(line 'write /before.txt written before the restart') \
$(keys 'service restart fs') ret $AGAIN ~ \
$(line 'cat /welcome') $(line 'cat /before.txt') $(line 'write /after.txt written after the restart') \
$(keys 'service kill fs') ret $AGAIN ~ \
$(line 'cat /after.txt') $(line 'cat /docs/readme') $(line 'write /killed.txt written after the kill') \
$(keys 'poweroff') ret"
L=$LOG.first
has "$L" '^\[fs\] the disk is encrypted: every request is answered Locked until a log-in unlocks it' "fs did not start the disk locked"
[ "$(count "$L" '^\[fs\] a log-in unlocked the disk')" -eq 1 ] || fail "$L: the disk was not unlocked by one log-in"
[ "$(count "$L" '^\[login\] the disk is locked - asking for a name$')" -eq 1 ] || fail "$L: the log-in asked for the disk again after fs started again"
has "$L" '^\[init\] stopped fs, when asked' "fs was not restarted"
has "$L" '^\[init\] killing fs, when asked' "fs was not killed"
[ "$(count "$L" '\[fs\] the disk opened again with the key kept in fs.s hold: no log-in asked')" -eq 2 ] \
    || fail "$L: fs did not open the disk with its kept key after the restart and after the kill"
hasnt "$L" 'the key kept in fs.s hold did not open the disk' "the kept key was refused"
hasnt "$L" 'the disk.s key could not be kept' "the key was not kept"
[ "$(count "$L" '^\[fs\] ready: TaajFS on the disk')" -ge 3 ] || fail "$L: fs did not serve the disk three times"
[ "$(count "$L" '^Hello from the host$')" -ge 2 ] || fail "$L: /welcome was not read before and after the restart"
has "$L" '^written before the restart$' "a file written before the restart was not read after it"
has "$L" '^written after the restart$' "a file written after the restart was not read after the kill"
has "$L" '^Read me, from the host$' "a file in a directory was not read after the kill"
hasnt "$L" 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED|\[init\] fs ended .* giving up' "something failed"

WRONG="$LONG:Wrong,name,or,password"
boot "$LOG.second" 400 "$(unlock ann wrong-one) $WRONG $(unlock ann $ANN) $LONG:ready,-,type,a,command \
$(line 'cat /after.txt') $(line 'cat /killed.txt') $(keys 'poweroff') ret"
L=$LOG.second
has "$L" '^\[fs\] the disk is encrypted: every request is answered Locked until a log-in unlocks it' "the disk was not locked again after a power-off"
hasnt "$L" 'opened again with the key kept' "a key was kept across a power-off"
has "$L" '^Wrong name or password\. Try again in [0-9]+ s\.$' "a wrong password was not refused"
[ "$(count "$L" '^\[fs\] a log-in unlocked the disk')" -eq 1 ] || fail "$L: ann's password did not unlock the disk"
has "$L" '^written after the restart$' "what was written after the restart is not on the disk"
has "$L" '^written after the kill$' "what was written after the kill is not on the disk"
hasnt "$L" 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED|\[init\] fs ended .* giving up' "something failed"

# Here, with ann's password: the disk clean, the files as written.
"$TFSTOOL" fsck "$DISK" > "$LOG.fsck" 2>&1 || { cat "$LOG.fsck"; fail "fsck found the disk damaged (log: $LOG.fsck)"; }
[ "$("$TFSTOOL" get "$DISK" killed.txt)" = "written after the kill" ] || fail "killed.txt is not on the disk as written"

# fsck's repair of the slot block (k109-repair-1). Bob's slot first: a slot
# change, so that the older superblock names a copy of its own (the disk
# made for the test has never changed its slots: both name one copy).
printf 'sesame-bob-3\n' > "$LOG.bob"
"$TFSTOOL" slot-add "$DISK" bob "$LOG.bob" > "$LOG.repair" 2>&1 || { cat "$LOG.repair"; fail "bob's slot was not added (log: $LOG.repair)"; }
rm -f "$LOG.bob"
# The copy the older superblock names: fsck's line without "the one
# log-ins read" (the image is the volume itself: no partition).
OLDER=$(TFSTOOL_USER= "$TFSTOOL" fsck "$DISK" | sed -n 's/^fsck: user slots: superblock [AB] names the copy at \([0-9]*\) (generation [0-9]*)$/\1/p')
[ -n "$OLDER" ] || fail "fsck did not say where the older superblock's copy is"
# The byte flipped, not set (stack-batch-1): byte 30 is the first slot's
# tag (header 24 + 6), BLAKE2b keyed by the volume's random id - so 0xff
# already one disk in 256, and then writing 0xff damaged nothing:
# aarch64-crypt-restart-test failed "fsck with no key did not find the
# damaged copy", fsck rightly finding the copy's BLAKE2b as named.
AT=$((OLDER * 4096 + 30))
WAS=$(dd if="$DISK" bs=1 skip=$AT count=1 status=none | od -An -tu1 | tr -d ' \n')
printf "\\$(printf '%03o' $((WAS ^ 255)))" | dd of="$DISK" bs=1 seek=$AT conv=notrunc status=none
st() { "$@" >> "$LOG.repair" 2>&1; echo $?; }
[ "$(st env TFSTOOL_USER= "$TFSTOOL" fsck "$DISK")" -eq 1 ] || fail "fsck with no key did not find the damaged copy (log: $LOG.repair)"
[ "$(st env TFSTOOL_USER= "$TFSTOOL" fsck "$DISK" --repair)" -eq 2 ] || fail "fsck with no key did not refuse to repair (log: $LOG.repair)"
[ "$(st "$TFSTOOL" fsck "$DISK")" -eq 1 ] || fail "fsck with ann's password did not find the damaged copy (log: $LOG.repair)"
[ "$(st "$TFSTOOL" fsck "$DISK" --repair)" -eq 1 ] || fail "fsck --repair did not repair the slot block (log: $LOG.repair)"
has "$LOG.repair" '^fsck: repaired: the user slot block written again at both its places' "fsck did not say it repaired the slot block"
[ "$(st env TFSTOOL_USER= "$TFSTOOL" fsck "$DISK")" -eq 0 ] || fail "the slot block is not clean with no key after the repair (log: $LOG.repair)"
[ "$(st "$TFSTOOL" fsck "$DISK")" -eq 0 ] || fail "the disk is not clean after the repair (log: $LOG.repair)"

boot "$LOG.third" 400 "$(unlock ann $ANN) $LONG:ready,-,type,a,command \
$(line 'cat /killed.txt') $(keys 'poweroff') ret"
L=$LOG.third
[ "$(count "$L" '^\[fs\] a log-in unlocked the disk')" -eq 1 ] || fail "$L: ann's password did not unlock the repaired disk"
has "$L" '^written after the kill$' "a file is not on the repaired disk"
hasnt "$L" 'the disk.s user slots:' "fs found the repaired slot block damaged"
hasnt "$L" 'KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED|\[init\] fs ended .* giving up' "something failed"

for log in "$LOG.first" "$LOG.second" "$LOG.fsck" "$LOG.repair" "$LOG.third"; do
    hasnt "$log" 'sesame' "a password is in the log"
done
echo "crypt-restart ($ARCH): one log-in unlocked the disk; fs restarted and killed, and each time opened it again with the key in its hold, no log-in asked, files read and written; locked again after a power-off; clean; a damaged slot block copy repaired by fsck, the disk unlocked after"
