#!/bin/sh
# image-build-host-test.sh - the images for TheTaaJ, made on the host
# before any boot (selfbuild-6, J97 step 6): the loaders and the signed
# kernels make built copied to another directory, without the images;
# build/selfbuild/image-build.sh run there by TheTaaJ's own shell
# language (tools/taaj-sh-host.rs) with the host's esptool and mkiso; and
# the PC's and AArch64's EFI partitions and the PC's ISO compared, byte
# for byte, with make's - which mkfs.fat and mtools made.
#
#   usage: image-build-host-test.sh SCRIPT TAAJ_SH ESPTOOL MKISO WORK
#
# WORK is a directory of its own (removed and made again; kept with
# KEEP=1: the host's run in WORK/tree, the tree before it in WORK/clean,
# for tools/image-build-test.sh).
set -eu
SCRIPT=$1
TAAJ_SH=$2
ESPTOOL=$3
MKISO=$4
WORK=$5
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)

fail() {
    echo "FAIL: image-build-host-test: $1"
    exit 1
}
OUTPUTS=${SCRIPT%.sh}.outputs
# A script with no ISO in it (image-build-aarch64.sh: AArch64's EFI
# partition alone, selfbuild-a64-1) needs no mkiso, nor the PC's files:
# MKISO may then be "none".
ISO=
grep -q '^\$MKISO ' "$SCRIPT" 2>/dev/null && ISO=yes
for file in "$SCRIPT" "$OUTPUTS" "$TAAJ_SH" "$ESPTOOL" ${ISO:+"$MKISO"}; do
    [ -f "$file" ] || fail "no $file"
done
case $WORK in
/var/tmp/taaj-image-host-test*) ;;
*) fail "WORK is not a directory this test removes: $WORK" ;;
esac
abs() { echo "$(cd "$(dirname "$1")" && pwd)/$(basename "$1")"; }
SCRIPT=$(abs "$SCRIPT")
OUTPUTS=${SCRIPT%.sh}.outputs
TAAJ_SH=$(abs "$TAAJ_SH")
ESPTOOL=$(abs "$ESPTOOL")
[ -z "$ISO" ] || MKISO=$(abs "$MKISO")
# What the script reads: the ISO's tree as iso64 leaves it but its EFI
# partition (stage 1 and 2, the stripped kernel), the MBR, both loaders,
# AArch64's kernel and both signatures - or, with no ISO, AArch64's
# loader, kernel and signature alone.
INPUTS="bootloader/build/uefi/BOOTAA64.EFI build/aarch64/Image build/aarch64/Image.sig"
[ -z "$ISO" ] || INPUTS="bootloader/build/stage1/mbr.bin bootloader/build/uefi/BOOTX64.EFI build/kernel64.elf.sig $INPUTS"
for file in $INPUTS; do
    [ -f "$ROOT/$file" ] || fail "no $file (make iso64 aarch64-esp)"
done
while read -r kind path; do
    [ -f "$ROOT/$path" ] || fail "make has made no $path (make iso64 aarch64-esp)"
done < "$OUTPUTS"
rm -rf "$WORK"
mkdir -p "$WORK/tree"
(cd "$ROOT" && tar -cf - --exclude=build/iso64/efiboot.img $INPUTS ${ISO:+build/iso64}) | (cd "$WORK/tree" && tar -xf -) \
    || fail "cannot copy the tree"
cp "$SCRIPT" "$WORK/tree/image-build.sh"
cp -r "$WORK/tree" "$WORK/clean"

# No SOURCE_DATE_EPOCH from here (env -i): the script's own stamps.
(cd "$WORK/tree" && env -i PATH=/usr/bin:/bin ESPTOOL="$ESPTOOL" MKISO="$MKISO" "$TAAJ_SH" image-build.sh) > "$WORK/build.txt" 2>&1 \
    || fail "the script stopped: $(tail -3 "$WORK/build.txt" | tr '\n' ' ')"
grep -aq '^== image-build: done' "$WORK/build.txt" || fail "the script did not finish: $(tail -2 "$WORK/build.txt" | tr '\n' ' ')"
python3 -I "$HERE/selfbuild-compare.py" --kinds image "$OUTPUTS" "$ROOT" "$WORK/tree" > "$WORK/compare.txt" \
    || fail "not make's: $(head -3 "$WORK/compare.txt" | tr '\n' ' ') (all: $WORK/compare.txt)"
# The tools the script ran: AArch64's has no ISO, so no mkiso.
TOOLS="esptool and mkiso"
[ -n "$ISO" ] || TOOLS=esptool
echo "image-build-host-test: TheTaaJ's $TOOLS, run by the script, made make's images - $(tail -1 "$WORK/compare.txt" | sed 's/^selfbuild-compare: //')"
[ "${KEEP:-}" = 1 ] || rm -rf "$WORK"
