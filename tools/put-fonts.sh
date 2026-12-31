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
# The proportional families (k235-fonts-2): DejaVu Sans's four faces in
# /fonts/sans and DejaVu Serif and Serif Bold in /fonts/serif, whole, as
# fonts-dejavu-core and fonts-dejavu-extra 2.37 ship them
# (fonts/README.txt) - for programs that ask for a family, NetSurf
# first (libc's taaj_fonts_load_family). DejaVu Sans Mono's four faces,
# whole, in /fonts/mono (webkit-1: WebKit's monospace, through
# Fontconfig; the terminal's own faces at the top of /fonts are cut to
# its characters). In directories of their own, so that the terminal
# and the toolkit, which look only at /fonts' own files, are not changed
# by them. DejaVu's licence goes with each.
for family in sans serif mono; do
    "$TFSTOOL" mkdir "$DISK" "fonts/$family" > /dev/null 2>&1
    for font in "$HERE"/fonts/"$family"/*.ttf; do
        name=$(basename "$font")
        "$TFSTOOL" rm "$DISK" "fonts/$family/$name" > /dev/null 2>&1
        "$TFSTOOL" put "$DISK" "fonts/$family/$name" "$font" > /dev/null || { echo "put-fonts: cannot put $family/$name on $DISK"; exit 1; }
        count=$((count + 1))
    done
    "$TFSTOOL" rm "$DISK" "fonts/$family/LICENSE-DejaVu.txt" > /dev/null 2>&1
    "$TFSTOOL" put "$DISK" "fonts/$family/LICENSE-DejaVu.txt" "$HERE/fonts/LICENSE-DejaVu.txt" > /dev/null || { echo "put-fonts: cannot put $family/LICENSE-DejaVu.txt on $DISK"; exit 1; }
done
# Their licences with them (term-14): DejaVu's for DejaVu Sans Mono's
# bold and oblique faces, the OFL for the Noto fonts.
for licence in LICENSE-DejaVu.txt LICENSE-OFL.txt; do
    "$TFSTOOL" rm "$DISK" "fonts/$licence" > /dev/null 2>&1
    "$TFSTOOL" put "$DISK" "fonts/$licence" "$HERE/fonts/$licence" > /dev/null || { echo "put-fonts: cannot put $licence on $DISK"; exit 1; }
done
# The input methods' dictionary (K234), made for the CJK font above
# from Unicode's Unihan (tools/unihan.sh), and Unicode's licence; the
# kana method's words (k234-k232-rest-1) with IPAdic's licence - made
# into build/ (`make ipadic-words`, tools/ipadic.sh; IMEWORDS names
# another copy), not kept in the repository: where it has not been made,
# left out, and kana converts a word at a time.
"$TFSTOOL" mkdir "$DISK" fonts/ime > /dev/null 2>&1
WORDS=${IMEWORDS:-$HERE/build/ipadic.imewords}
for file in unihan.imedict LICENSE-unicode ipadic.imewords LICENSE-ipadic; do
    from=$HERE/imedict/data/$file
    if [ "$file" = ipadic.imewords ]; then
        from=$WORDS
        [ -f "$from" ] || { echo "put-fonts: no $from (make ipadic-words): the kana method's words left out"; continue; }
    fi
    "$TFSTOOL" rm "$DISK" "fonts/ime/$file" > /dev/null 2>&1
    "$TFSTOOL" put "$DISK" "fonts/ime/$file" "$from" > /dev/null || { echo "put-fonts: cannot put $file on $DISK"; exit 1; }
done
echo "put-fonts: $count fonts in /fonts (/fonts/sans, /fonts/serif and /fonts/mono with them), the input methods' dictionary in /fonts/ime"
