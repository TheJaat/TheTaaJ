#!/bin/sh
# profile-run.sh - J115: where TheTaaJ's time goes while small files are
# made, looked up, read and removed: `fsbench small SIZE COUNT` in the
# background, and `profile` (K140) sampling every CPU meanwhile - the
# kernel's functions by name, programs by name and address.
#
#   usage: profile-run.sh ISO WORK FSBENCH PROFILE [SIZE COUNT SECONDS]
#
# One CPU, KVM where there is one (TAAJ_ACCEL), as smallfiles-test.sh.
# The profile is in WORK/profile.log.text.
set -u
ISO=$1
WORK=$2
FSBENCH=$3
PROFILE=$4
SIZE=${5:-0}
COUNT=${6:-10000}
SECONDS_=${7:-10}
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
keys() { python3 -I "$SCRIPTS/key-names.py" "$1"; }
mkdir -p "$WORK"
rm -f "$WORK/disk"
"$TFSTOOL" mkfs "$WORK/disk" 65536 > /dev/null && truncate -s 256M "$WORK/disk" && "$TFSTOOL" mkdir "$WORK/disk" bin > /dev/null \
    && "$TFSTOOL" put "$WORK/disk" bin/fsbench "$FSBENCH" > /dev/null && "$TFSTOOL" put "$WORK/disk" bin/profile "$PROFILE" > /dev/null \
    || { echo "cannot make the disk"; exit 1; }
STEPS="$(keys "with files fsbench small $SIZE $COUNT &") ret ~ $(keys "profile -s $SECONDS_ -n 40") ret ~~ ~~ $(keys 'wait') ret ~~ ~~ ~~ ~~ $(keys 'echo == end ==') ret ~"
DISK="$WORK/disk" SMP=1 KEYS="$STEPS" "$SCRIPTS/qemu-boot.sh" "$ISO" "$WORK/profile.log" 1200 > /dev/null 2>&1
rm -f "$WORK/disk"
tr -d '\r\f' < "$WORK/profile.log" > "$WORK/profile.log.text"
grep -aE '^profile: |^ +[0-9]+\.[0-9]% ' "$WORK/profile.log.text"
grep -aq '^== end ==$' "$WORK/profile.log.text" || { echo "the run did not finish"; exit 1; }
