#!/bin/sh
# put-fonts.sh DISK - the fonts programs load from the disk (K117) on a
# TaajFS disk, in /fonts: fonts/disk/*.ttf (tools/make-fonts.py made
# them; fonts/README.txt). A program finds them there the first time it
# meets a character the built-in fonts do not have - Chinese, Japanese,
# Korean, the Indian scripts, Thai. A file already there is replaced.
set -u
# Byte order for every sort and glob below (repro-2): the order files go
# on the disk is where each lands, and a locale's collation (en_US sorts
# Etc/GMT+1 and Etc/GMT-1, or a-b and a_b, its own way) would make two
# hosts' disks differ.
export LC_ALL=C
DISK=$1
HERE=$(dirname "$0")/..
TFSTOOL=${TFSTOOL:-tools/tfstool-rs/target/release/tfstool}
"$TFSTOOL" mkdir "$DISK" fonts > /dev/null 2>&1
count=0
for font in "$HERE"/fonts/disk/*.ttf; do
    name=$(basename "$font")
    "$TFSTOOL" rm "$DISK" "fonts/$name" > /dev/null 2>&1
    "$TFSTOOL" put "$DISK" "fonts/$name" "$font" > /dev/null || { echo "put-fonts: cannot put $name on $DISK"; exit 1; }
    count=$((count + 1))
done
# Their licences with them (term-14): DejaVu's for DejaVu Sans Mono's
# bold and oblique faces, the OFL for the Noto fonts.
for licence in LICENSE-DejaVu.txt LICENSE-OFL.txt; do
    "$TFSTOOL" rm "$DISK" "fonts/$licence" > /dev/null 2>&1
    "$TFSTOOL" put "$DISK" "fonts/$licence" "$HERE/fonts/$licence" > /dev/null || { echo "put-fonts: cannot put $licence on $DISK"; exit 1; }
done
# The input methods' dictionary (K234), made for the CJK font above
# from Unicode's Unihan (tools/unihan.sh), and Unicode's licence.
"$TFSTOOL" mkdir "$DISK" fonts/ime > /dev/null 2>&1
for file in unihan.imedict LICENSE-unicode; do
    "$TFSTOOL" rm "$DISK" "fonts/ime/$file" > /dev/null 2>&1
    "$TFSTOOL" put "$DISK" "fonts/ime/$file" "$HERE/imedict/data/$file" > /dev/null || { echo "put-fonts: cannot put $file on $DISK"; exit 1; }
done
echo "put-fonts: $count fonts in /fonts, the input methods' dictionary in /fonts/ime"
