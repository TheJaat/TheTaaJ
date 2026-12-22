#!/bin/sh
# image-build-test.sh - TheTaaJ makes its own images (selfbuild-6, J97
# step 6): its sh runs build/selfbuild/image-build.sh with esptool and
# mkiso built for TheTaaJ (disktools64), which make the PC's and
# AArch64's EFI partitions and the PC's ISO from the loaders and signed
# kernels make built. The three are compared, byte for byte, with the
# host's run of the same script (and that run with make's own images).
#
#   usage: image-build-test.sh IMAGE DISK LOG SCRIPT ESPTOOL MKISO TAAJ_SH HOST_ESPTOOL HOST_MKISO
#
# IMAGE boots; DISK is a test disk (make-test-disk). ESPTOOL and MKISO
# are TheTaaJ's (RUST_STD_DIR/esptool-x86_64, mkiso-x86_64); TAAJ_SH,
# HOST_ESPTOOL and HOST_MKISO the host's.
#
# ARCH=aarch64 in the environment (selfbuild-a64-1; make
# aarch64-image-build-test): AArch64's image on an AArch64 TheTaaJ -
# SCRIPT build/selfbuild/image-build-aarch64.sh (its EFI partition alone:
# AArch64 has no ISO), ESPTOOL RUST_STD_DIR/esptool-aarch64, MKISO and
# HOST_MKISO "none", IMAGE the kernel's Image. tools/selfbuild-arch.sh
# says what differs.
#
# Not run on a development day; written and checked with sh -n and
# make -n (selfbuild-6). Short: two FAT images of 16 and 32 MiB and an
# ISO of some 30 MB, written by TheTaaJ's file service; not in test64.
set -eu
IMAGE=$1
DISK=$2
LOG=$3
SCRIPT=$4
ESPTOOL=$5
MKISO=$6
TAAJ_SH=$7
HOST_ESPTOOL=$8
HOST_MKISO=$9
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
. "$HERE/selfbuild-arch.sh"
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
OUTPUTS=${SCRIPT%.sh}.outputs
PLACE=/var/tmp/taaj-image-build
# Four waits of ninety seconds at most (each ends when the line has run);
# on AArch64 (TCG, selfbuild-arch.sh's rule) one EFI partition of 32 MiB,
# 0.03 s on the host: the hour every AArch64 limit has at least, forty
# waits.
WAIT=$(limit "$(waits 4)" "$(waits 40)")
TIME_LIMIT=$(limit 600 3600)

fail() {
    echo "FAIL: $1 (log: $LOG)"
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
# MKISO "none": the script makes no ISO (AArch64's).
[ "$MKISO" = none ] && MKISO=
for tool in "$ESPTOOL" ${MKISO:+"$MKISO"}; do
    [ -f "$tool" ] || fail "no $tool (make disktools64, or disktools-aarch64)"
done
WORK=$(cd "$(dirname "$LOG")" && pwd)/$(basename "$LOG").work
case $WORK in
*/image-build.log.work) ;;
*) fail "LOG is not image-build.log: $LOG" ;;
esac
rm -rf "$WORK"
mkdir -p "$WORK"
# 1. The host's run: make's images (or this stops), and what TheTaaJ's
# must be.
KEEP=1 "$HERE/image-build-host-test.sh" "$SCRIPT" "$TAAJ_SH" "$HOST_ESPTOOL" "$HOST_MKISO" /var/tmp/taaj-image-host-test-boot \
    || fail "the host's run of the script is not make's"
mv /var/tmp/taaj-image-host-test-boot/tree "$WORK/host"
mv /var/tmp/taaj-image-host-test-boot/clean "$WORK/tree"
rm -rf /var/tmp/taaj-image-host-test-boot

# 2. TheTaaJ's tools in bin (as diskbuild-test puts tfstool), the tree in PLACE.
put bin/esptool "$ESPTOOL"
[ -z "$MKISO" ] || put bin/mkiso "$MKISO"
directory var
directory var/tmp
DISK_PLACE=${PLACE#/}
for d in $(cd "$WORK/tree" && find . -type d | sort); do
    d=${d#./}
    [ "$d" = . ] && d=
    directory "$DISK_PLACE${d:+/$d}"
done
for f in $(cd "$WORK/tree" && find . -type f | sort); do
    put "$DISK_PLACE/${f#./}" "$WORK/tree/${f#./}"
done

steps="$(keys "cd $PLACE") ret ~"
steps="$steps $(keys 'echo == build ==') ret ~ $(keys 'time with programs sh image-build.sh') ret$WAIT"
steps="$steps $(keys 'echo == end ==') ret ~"
echo "Booting $MACHINE_NAME: TheTaaJ makes its images (log: $LOG; at most $TIME_LIMIT s)..."
DISK=$DISK KEYS="$steps" SMP=2 MEMORY=1G "$BOOT" "$IMAGE" "$LOG" "$TIME_LIMIT" > /dev/null 2> "$LOG.err" || true
tr -d '\r' < "$LOG" > "$WORK/log"
grep -aq '== end ==$' "$WORK/log" || fail "the steps did not all run (the machine stopped, or a step took too long)"
awk '$0 == "== build ==" || /> == build ==$/ { on = 1; next } /(^|> )== end ==$/ { on = 0 } on' "$WORK/log" > "$WORK/build.txt"
grep -aE '^(error|FAIL)|^esptool: |^mkiso: ' "$WORK/build.txt" | head -3 > "$WORK/errors.txt" || true
[ -s "$WORK/errors.txt" ] && fail "the build on TheTaaJ said: $(head -1 "$WORK/errors.txt")"
grep -aq '^== image-build: done' "$WORK/build.txt" \
    || fail "the script did not finish on TheTaaJ; its last lines: $(tail -3 "$WORK/build.txt" | tr '\n' ' ')"
while read -r kind path; do
    mkdir -p "$WORK/taaj/$(dirname "$path")"
    "$TFSTOOL" get "$DISK" "$DISK_PLACE/$path" > "$WORK/taaj/$path" 2> /dev/null || fail "TheTaaJ's run made no $path"
done < "$OUTPUTS"
python3 -I "$HERE/selfbuild-compare.py" --kinds image "$OUTPUTS" "$WORK/host" "$WORK/taaj" > "$WORK/compare.txt" \
    || fail "made on TheTaaJ, not the host's: $(head -3 "$WORK/compare.txt" | tr '\n' ' ') (all: $WORK/compare.txt)"
took=$(grep -aEo '^took [0-9.]+ s' "$WORK/build.txt" | head -1)
echo "image-build ($ARCH): TheTaaJ made its images${took:+ in ${took#took }}: $(tail -1 "$WORK/compare.txt" | sed 's/^selfbuild-compare: //') as the host's run, which are make's"
