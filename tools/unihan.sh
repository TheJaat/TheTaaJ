#!/bin/sh
# unihan.sh - makes imedict/data/unihan.imedict, the input methods'
# dictionary (K234), from Unicode's Unihan database.
#
#   usage: tools/unihan.sh
#
# Unihan.zip (8 MB) is not in this repository: it is downloaded once into
# host-tools/unihan (git ignores host-tools), checked against the SHA-256
# recorded here (Unicode 18.0.0's, as downloaded on 2026-12-15), and
# unpacked beside it. tools/mkimedict then writes the dictionary,
# keeping what fonts/disk/NotoSansCJK-Regular.ttf draws. The dictionary
# itself is in the repository, so a build needs none of this; run it
# again for a new Unihan or a new font, and commit what changed.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
VERSION=18.0.0
URL=https://www.unicode.org/Public/$VERSION/ucd/Unihan.zip
SHA256=4c93ea9c1f636451729a840978f1667a53886af37ba854fdcce109721c63d43e
DIR=$ROOT/host-tools/unihan
ZIP=$DIR/Unihan-$VERSION.zip

mkdir -p "$DIR"
exec 9> "$ZIP.lock"
flock 9
if [ ! -f "$ZIP" ]; then
    echo "unihan: downloading Unihan $VERSION (8 MB)..."
    curl -sSfL -o "$ZIP.part" "$URL" || { echo "unihan: the download failed" >&2; exit 1; }
    mv "$ZIP.part" "$ZIP"
fi
echo "$SHA256  $ZIP" | sha256sum -c --quiet - \
    || { echo "unihan: $ZIP is not Unihan $VERSION (its SHA-256 differs); remove it to download again" >&2; exit 1; }
FILES=$DIR/$VERSION
if [ ! -f "$FILES/Unihan_Readings.txt" ]; then
    rm -rf "$FILES"
    mkdir -p "$FILES"
    unzip -q "$ZIP" -d "$FILES"
fi
exec 9>&-

cd "$ROOT/tools/mkimedict"
CARGO_BUILD_JOBS=2 nice -n 19 cargo run --release -q -- "$FILES" "$ROOT/fonts/disk/NotoSansCJK-Regular.ttf" "$ROOT/imedict/data/unihan.imedict"
