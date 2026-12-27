#!/bin/sh
# scrub-test.sh - a scrub on TheTaaJ (J116, copies-2, j116-mend-1): a
# disk made with copies of its metadata (tfstool copies), and three of
# its blocks damaged on the host before the boot - the directory block
# of d, the inode of d/kept.txt, and the inode of d/unread.txt. Typed at
# the shell:
#
#   cat d/kept.txt      read whole: each damaged block read from its copy,
#                       and written again from it as it is read
#   scrub               the file service mends the one not read: "1
#                       mended", and says 2 were mended as read
#
# After the boot, on the host: tfstool fsck is clean, and each damaged
# block equals its copy again.
#
#   usage: scrub-test.sh ISO DISK LOG USER_BIN
#
# TEST_SCRIPTS, if set: where qemu-boot.sh and key-names.py are (k168-3) -
# tools/on-aarch64.sh sets it to its shim, whose qemu-boot.sh boots
# AArch64's virt machine; kernel64/scripts otherwise. ISO is then
# AArch64's kernel image and USER_BIN its programs.

set -u
ISO=$1
DISK=$2
LOG=$3
BIN=$4
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SCRIPTS=${TEST_SCRIPTS:-$ROOT/kernel/kernel64/scripts}
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
TEXT="this file was kept through two damaged blocks"

fail() {
    echo "FAIL: $1"
    exit 1
}
keys() { python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"; }
line() { echo "$(keys "$1") ret ~"; }

rm -f "$DISK"
"$TFSTOOL" mkfs "$DISK" 4096 > /dev/null || fail "cannot make $DISK"
"$TFSTOOL" mkdir "$DISK" bin > /dev/null || fail "cannot make bin"
for program in cat scrub; do
    "$TFSTOOL" put "$DISK" "bin/$program" "$BIN/$program" > /dev/null || fail "cannot put $program"
done
# Its /bin signed, as a real disk's is (K106, big-disks-hib-1): the
# shell checks each program it starts there against /bin/signed. Before
# d's files, so that the blocks found below are theirs.
"$SCRIPTS/sign-disk.sh" "$DISK" || fail "cannot sign $DISK"
"$TFSTOOL" mkdir "$DISK" d > /dev/null || fail "cannot make d"
printf '%s\n' "$TEXT" > "$DISK.kept"
"$TFSTOOL" put "$DISK" d/kept.txt "$DISK.kept" > /dev/null || fail "cannot put kept.txt"
"$TFSTOOL" put "$DISK" d/unread.txt "$DISK.kept" > /dev/null || fail "cannot put unread.txt"
rm -f "$DISK.kept"
"$TFSTOOL" copies "$DISK" > /dev/null || fail "cannot give the volume copies"

# The three blocks, from tfstool dump: d's directory block, the two inodes.
"$TFSTOOL" dump "$DISK" > "$DISK.dump" || fail "cannot dump $DISK"
dir=$(awk '/^    d\/$/ { getline; sub(":", "", $3); print $3; exit }' "$DISK.dump")
inode=$(awk '/kept.txt/ { for (i = 1; i < NF; i++) if ($i == "inode") { print $(i + 1); exit } }' "$DISK.dump")
unread=$(awk '/unread.txt/ { for (i = 1; i < NF; i++) if ($i == "inode") { print $(i + 1); exit } }' "$DISK.dump")
rm -f "$DISK.dump"
[ -n "$dir" ] && [ -n "$inode" ] && [ -n "$unread" ] || fail "cannot find d's block ($dir), kept.txt's inode ($inode) or unread.txt's ($unread)"

# copy_of (taajfs/src/format.rs), and a block compared with its copy.
pair() { # pair IMAGE BLOCK -> "same" or "differ"
    python3 -I -c '
import sys
data = open(sys.argv[1], "rb").read()
total = len(data) // 4096
n = int(sys.argv[2])
span = max(total - 2, 2)
copy = 2 + ((n - 2) % span + span // 2) % span
print("same" if data[n * 4096:(n + 1) * 4096] == data[copy * 4096:(copy + 1) * 4096] else "differ")
' "$1" "$2"
}
# unread.txt's block damaged first, by `tfstool damage` (damage-1), the
# command M5's manual test gives the user: it opens the volume, and a read
# through a block already damaged would mend it on the host (the first
# run of this, with the other two damaged first: d's block was mended
# before the boot, and only 1 was mended as read). Then two by hand.
"$TFSTOOL" damage "$DISK" d/unread.txt | grep -q "^damage: d/unread.txt's block $unread damaged" || fail "tfstool damage did not damage unread.txt's block $unread"
[ "$(pair "$DISK" "$unread")" = differ ] || fail "block $unread is not damaged"
for block in "$dir" "$inode"; do
    python3 -I -c '
import sys
with open(sys.argv[1], "r+b") as f:
    f.seek(int(sys.argv[2]) * 4096 + 100)
    byte = f.read(1)
    f.seek(int(sys.argv[2]) * 4096 + 100)
    f.write(bytes([byte[0] ^ 0x40]))
' "$DISK" "$block" || fail "cannot damage block $block"
    [ "$(pair "$DISK" "$block")" = differ ] || fail "block $block is not damaged"
done
echo "Damaged block $dir (d's directory), block $inode (kept.txt's inode) and block $unread (unread.txt's); booting (log: $LOG)..."

KEYS="$(line 'cat d/kept.txt') $(line 'scrub') $(line 'echo == end ==')"
KEYS="$KEYS" SMP=2 QEMU_ARGS="-drive file=$DISK,format=raw,if=none,cache=unsafe,id=d0 -device virtio-blk-pci,drive=d0" \
    "$SCRIPTS/qemu-boot.sh" "$ISO" "$LOG" 120 > /dev/null 2>&1

grep -aq '== end ==' "$LOG" || fail "the commands did not all run (log: $LOG)"
grep -aE 'FAILED|KERNEL PANIC|CPU EXCEPTION|panicked' "$LOG" && fail "something failed (log: $LOG)"
grep -aqF "$TEXT" "$LOG" || fail "d/kept.txt was not read whole (log: $LOG)"
grep -aq 'scrub: [0-9]* metadata blocks read with their copies; 1 mended, 0 lost, 0 unknown' "$LOG" \
    || { grep -a 'scrub' "$LOG"; fail "scrub did not say 1 mended (log: $LOG)"; }
said=$(grep -ao '\[fs\] scrubbed: .*' "$LOG" | head -1)
[ -n "$said" ] || fail "the file service did not say it scrubbed (log: $LOG)"
case "$said" in
    *"; 2 mended as read since mounted"*) ;;
    *) fail "the file service did not say 2 were mended as read: $said (log: $LOG)" ;;
esac
"$TFSTOOL" fsck "$DISK" > "$DISK.fsck" 2>&1 || { cat "$DISK.fsck"; fail "fsck found the volume damaged"; }
grep -q "fsck: clean" "$DISK.fsck" || { cat "$DISK.fsck"; fail "fsck is not clean"; }
for block in "$dir" "$inode" "$unread"; do
    [ "$(pair "$DISK" "$block")" = same ] || fail "block $block still differs from its copy"
done
echo "scrub: d/kept.txt read whole through two damaged blocks, both mended as read; scrub mended the third; fsck clean, each equal to its copy"
echo "scrub: $said"
rm -f "$DISK" "$DISK.fsck"
