#!/bin/sh
# make-disks.sh - the two benchmark disks (bench-1): 512 MiB raw images,
# one TaajFS with taajbench as a signed package, one ext4 (4 KiB blocks)
# with taajbench in /bin. Nothing else on either.
#
#   usage: make-disks.sh OUTDIR TAAJ_TAAJBENCH LINUX_TAAJBENCH
#   environment (the Makefile exports the last two):
#     TFSTOOL         tfstool (tfstool-rs)
#     PKGTOOL         pkgtool
#     TAAJ_SIGN_KEY   the tree's signing key, without .seed and .pub
#     PACKAGE_VERSION the package's version (0.1.0)
set -eu
[ $# -eq 3 ] || { echo "usage: make-disks.sh OUTDIR TAAJ_TAAJBENCH LINUX_TAAJBENCH" >&2; exit 2; }
OUT=$1
TAAJ_BIN=$2
LINUX_BIN=$3
# OUTDIR has files removed in it: never empty, the root, or a name with
# spaces or a leading dash.
case $OUT in
    '' | / | -* | *' '* | *'
'*) echo "make-disks: refusing OUTDIR '$OUT'" >&2; exit 2 ;;
esac
[ -f "$TAAJ_BIN" ] && [ -f "$LINUX_BIN" ] || { echo "make-disks: no $TAAJ_BIN or $LINUX_BIN" >&2; exit 2; }
HERE=$(cd "$(dirname "$0")" && pwd)
: "${TFSTOOL:?}" "${PKGTOOL:?}" "${TAAJ_SIGN_KEY:?}"
VERSION=${PACKAGE_VERSION:-0.1.0}
BLOCKS=131072 # 512 MiB of 4 KiB blocks
mkdir -p "$OUT"

# TheTaaJ: taajbench as a package in /packages, in use at /system/bin,
# where the shell gives it its package's manifest (bench/taajbench.manifest:
# files, programs, the network) - a program put in /bin gets only the
# names of a built-in manifest of its name, and there is none.
disk=$OUT/taaj-disk.img
rm -rf "$disk" "$OUT/taaj-pkg" "$OUT/taaj-bin"
mkdir -p "$OUT/taaj-pkg" "$OUT/taaj-bin"
cp "$TAAJ_BIN" "$OUT/taaj-bin/taajbench"
"$TFSTOOL" mkfs "$disk" $BLOCKS > /dev/null
truncate -s $((BLOCKS * 4096)) "$disk"
"$PKGTOOL" programs "$OUT/taaj-pkg" --key "$TAAJ_SIGN_KEY.seed" --version "$VERSION" --bin "$OUT/taaj-bin" \
    --manifests "$HERE" taajbench > /dev/null
"$TFSTOOL" mkdir "$disk" packages > /dev/null
"$TFSTOOL" mkdir "$disk" packages/trusted > /dev/null
"$TFSTOOL" put "$disk" packages/trusted/build.pub "$TAAJ_SIGN_KEY.pub" > /dev/null
"$TFSTOOL" put "$disk" "packages/taajbench-$VERSION.pkg" "$OUT/taaj-pkg/taajbench.pkg" > /dev/null
echo "taajbench $VERSION" > "$OUT/taaj-active"
"$TFSTOOL" put "$disk" packages/active "$OUT/taaj-active" > /dev/null
rm -rf "$OUT/taaj-pkg" "$OUT/taaj-bin" "$OUT/taaj-active"

# Linux: ext4 made with its files in place (mkfs.ext4 -d, no root needed).
disk=$OUT/linux-disk.img
rm -rf "$disk" "$OUT/linux-stage"
mkdir -p "$OUT/linux-stage/bin"
cp "$LINUX_BIN" "$OUT/linux-stage/bin/taajbench"
truncate -s $((BLOCKS * 4096)) "$disk"
mkfs.ext4 -q -F -b 4096 -d "$OUT/linux-stage" "$disk"
rm -rf "$OUT/linux-stage"
echo "make-disks: $OUT/taaj-disk.img (TaajFS) and $OUT/linux-disk.img (ext4), 512 MiB each"
