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
rm -f "$LOG.high" "$LOG.own"
echo "shrink: on $ARCH, two CPUs - $NEW -> $OLD blocks online, a file, a snapshot and a clone moved from past the end; refused on /tmp and when too small; read back here, clean"
exit 0
