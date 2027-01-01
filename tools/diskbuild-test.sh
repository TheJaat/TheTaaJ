#!/bin/sh
# diskbuild-test.sh: TheTaaJ makes a TaajFS disk with its own tfstool and
# pkgtool, and it is the disk the host made, byte for byte (selfbuild-5,
# J97/J25 step 5).
#
#   usage: diskbuild-test.sh IMAGE DISK LOG TFSTOOL_TAAJ PKGTOOL_TAAJ PLAN REFERENCE
#
# IMAGE boots; DISK is a test disk (make's make-test-disk) on which
# TFSTOOL_TAAJ and PKGTOOL_TAAJ (built for x86_64-unknown-taaj, make
# disktools64, and signed into its /bin/signed by make's sign-disk-for) go
# as /bin/tfstool and /bin/pkgtool, and PLAN (tools/diskbuild-plan.sh's
# directory: the programs, their manifests, the signing key, the test
# disk's own files, make-disk.sh) as /diskbuild. TheTaaJ runs make-disk.sh
# there in the reproducible mode, SOURCE_DATE_EPOCH the host's (repro-2:
# TAAJ_REPRODUCIBLE=1), and the test.disk it makes is taken off DISK and
# compared with REFERENCE, the host's (make repro-test-disk, the same
# inputs, the same key) by tools/repro-disk-compare.sh.
#
# What only this boot shows: that std's File, seek, set_len and rename
# work for the tools on TheTaaJ's file service (a 32 MiB image, written a
# 4 KiB block at a time, every block a commit of the volume it is on),
# that getrandom gives pkgtool's programs their bytes (the mode needs none,
# but the tools read none either way), and that nothing the tools do
# differs between the host and TheTaaJ - a byte apart is a fault in one
# of them, in std for TheTaaJ, in libc or in the file service.
set -eu

IMAGE=$1
DISK=$2
LOG=$3
TFSTOOL_TAAJ=$4
PKGTOOL_TAAJ=$5
PLAN=$6
REFERENCE=$7
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
PLACE=diskbuild
# Twelve waits of ninety seconds at most: the disk made. Under TCG on the
# other laptop the tools' work is a few thousand commits on the volume.
WAIT='~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~ ~~'

fail() {
    echo "FAIL: diskbuild: $1 (log: $LOG)"
    exit 1
}
keys() {
    python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"
}
put() {
    "$TFSTOOL" put "$DISK" "$1" "$2" > /dev/null || fail "cannot put $1 on the disk"
}
directory() {
    "$TFSTOOL" ls "$DISK" "$1" > /dev/null 2>&1 || "$TFSTOOL" mkdir "$DISK" "$1" > /dev/null || fail "cannot make $1 on the disk"
}
for file in "$TFSTOOL_TAAJ" "$PKGTOOL_TAAJ" "$PLAN/make-disk.sh" "$REFERENCE"; do
    [ -f "$file" ] || fail "no $file"
done
[ -n "${SOURCE_DATE_EPOCH:-}" ] || fail "no SOURCE_DATE_EPOCH: the host's disk was made with one (make exports it)"
case $SOURCE_DATE_EPOCH in *[!0-9]*) fail "SOURCE_DATE_EPOCH is not a number: $SOURCE_DATE_EPOCH" ;; esac

WORK=$(cd "$(dirname "$LOG")" && pwd)/$(basename "$LOG").work
rm -rf "$WORK"
mkdir -p "$WORK"

# The tools in /bin (signed by make for these bytes), the plan at /diskbuild.
directory bin
"$TFSTOOL" rm "$DISK" bin/tfstool > /dev/null 2>&1 || true
"$TFSTOOL" rm "$DISK" bin/pkgtool > /dev/null 2>&1 || true
put bin/tfstool "$TFSTOOL_TAAJ"
put bin/pkgtool "$PKGTOOL_TAAJ"
directory "$PLACE"
for d in $(cd "$PLAN" && find . -mindepth 1 -type d | LC_ALL=C sort); do
    directory "$PLACE/${d#./}"
done
for f in $(cd "$PLAN" && find . -type f | LC_ALL=C sort); do
    put "$PLACE/${f#./}" "$PLAN/${f#./}"
done
free=$("$TFSTOOL" ls "$DISK" 2>/dev/null | grep -Eo '[0-9]+ blocks free' | grep -Eo '^[0-9]+') || fail "cannot read the disk's free blocks"
# The disk made (8192 blocks), its packages (as big as the programs) and
# its signed list, and as much again for the copies a commit makes.
need=$(( 8192 * 2 + 2 * $(du -sk "$PLAN" | cut -f1) / 4 ))
[ "$free" -ge "$need" ] || fail "the boot disk has $free blocks free; making the disk needs about $need (DISKBUILD_BLOCKS)"

step() { # step NAME COMMAND...
    out="$(keys "echo == $1 ==") ret ~"
    shift
    for command in "$@"; do out="$out $(keys "$command") ret ~"; done
    echo "$out"
}
steps="$(keys "cd /$PLACE") ret ~"
steps="$steps $(step tools 'tfstool' 'pkgtool')"
steps="$steps $(keys 'export TAAJ_REPRODUCIBLE=1') ret ~ $(keys "export SOURCE_DATE_EPOCH=$SOURCE_DATE_EPOCH") ret ~"
steps="$steps $(keys 'echo == make ==') ret ~ $(keys 'time with programs sh make-disk.sh') ret $WAIT"
steps="$steps $(keys 'echo == end ==') ret ~"

echo "Booting x86_64: TheTaaJ makes a test disk with its own tfstool and pkgtool (log: $LOG)..."
DISK=$DISK KEYS="$steps" SMP=2 MEMORY=1G "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG" 1500 > /dev/null 2> "$LOG.err" || true
tr -d '\r' < "$LOG" > "$WORK/log"
part() { # part NAME: the lines after "== NAME ==", up to the next mark
    awk -v start="== $1 ==" '$0 == start || index($0, "> " start) && substr($0, length($0) - length(start) + 1) == start { on = 1; next } /(^|> )== [a-z-]+ ==$/ { on = 0 } on' "$WORK/log"
}
grep -aq '== end ==$' "$WORK/log" || fail "the steps did not all run (the disk took too long, or the machine stopped)"
# Each tool with no arguments says how it is used: it runs on TheTaaJ.
part tools > "$WORK/tools.txt"
grep -aqi 'usage' "$WORK/tools.txt" || fail "tfstool or pkgtool did not run on TheTaaJ: $(head -3 "$WORK/tools.txt" | tr '\n' ' ')"
part make > "$WORK/make.txt"
grep -aE '"(tfstool|pkgtool|sh)" killed' "$WORK/log" && fail "tfstool, pkgtool or sh was killed"
"$TFSTOOL" get "$DISK" "$PLACE/make-disk.log" > "$WORK/make-disk.log" 2>/dev/null || true
grep -aq 'make-disk: test.disk made' "$WORK/make.txt" \
    || fail "make-disk.sh did not finish: $(grep -a 'make-disk:' "$WORK/make.txt" | head -1) (the tools' own words: $WORK/make-disk.log)"

"$TFSTOOL" get "$DISK" "$PLACE/test.disk" > "$WORK/test.disk" || fail "no $PLACE/test.disk on the disk"
"$ROOT/tools/repro-disk-compare.sh" "$REFERENCE" "$WORK/test.disk" \
    || fail "the disk TheTaaJ made is not the host's (both: $REFERENCE, $WORK/test.disk; the tools' words: $WORK/make-disk.log)"
took=$(grep -aEo '^took [0-9.]+ s' "$WORK/make.txt" | head -1)
echo "diskbuild: TheTaaJ's tfstool and pkgtool made test.disk${took:+ in ${took#took }}; it is the host's, byte for byte ($(wc -c < "$WORK/test.disk") bytes, sha256 $(sha256sum "$WORK/test.disk" | cut -c1-16)...)"
