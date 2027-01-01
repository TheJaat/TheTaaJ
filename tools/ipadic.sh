#!/bin/sh
# ipadic.sh - makes the kana method's word dictionary (K234,
# k234-k232-rest-1), ipadic.imewords, from IPAdic.
#
#   usage: tools/ipadic.sh [OUT]   (OUT: build/ipadic.imewords if not given)
#
# `make ipadic-words` runs it; the disks and host tests that need the
# dictionary depend on that. It is not kept in the repository (6.1 MiB,
# and more with each change of mkimewords): made from the pinned download
# the same, byte for byte, every time.
#
# mecab-ipadic-2.7.0-20070801.tar.gz (12 MB) is not in this repository:
# it is downloaded once into host-tools/ipadic (git ignores host-tools)
# from Debian's archive (the upstream tarball, unchanged: Debian's
# "+main.orig" is the same bytes as SourceForge's), checked against the
# SHA-256 recorded here, unpacked, and its EUC-JP files turned into
# UTF-8 beside it (iconv). tools/mkimewords then writes the dictionary,
# keeping the Jojo kanji of imedict/data/unihan.imedict and what
# fonts/disk/NotoSansCJK-Regular.ttf draws. IPAdic's licence
# (imedict/data/LICENSE-ipadic, its COPYING) is in the repository and is
# checked against the download's.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
VERSION=2.7.0-20070801
URL=http://deb.debian.org/debian/pool/main/m/mecab-ipadic/mecab-ipadic_$VERSION+main.orig.tar.gz
SHA256=b62f527d881c504576baed9c6ef6561554658b175ce6ae0096a60307e49e3523
OUT=${1:-$ROOT/build/ipadic.imewords}
case $OUT in /*) ;; *) OUT=$(pwd)/$OUT ;; esac
DIR=$ROOT/host-tools/ipadic
TAR=$DIR/mecab-ipadic-$VERSION.tar.gz

mkdir -p "$DIR"
exec 9> "$TAR.lock"
flock 9
if [ ! -f "$TAR" ]; then
    echo "ipadic: downloading mecab-ipadic $VERSION (12 MB)..."
    curl -sSfL -o "$TAR.part" "$URL" || { echo "ipadic: the download failed" >&2; exit 1; }
    mv "$TAR.part" "$TAR"
fi
echo "$SHA256  $TAR" | sha256sum -c --quiet - \
    || { echo "ipadic: $TAR is not mecab-ipadic $VERSION (its SHA-256 differs); remove it to download again" >&2; exit 1; }
FILES=$DIR/$VERSION-utf8
if [ ! -f "$FILES/matrix.def" ]; then
    rm -rf "$DIR/$VERSION" "$FILES"
    mkdir -p "$DIR/$VERSION" "$FILES"
    tar xzf "$TAR" -C "$DIR/$VERSION" --strip-components=1
    for file in "$DIR/$VERSION"/*.csv "$DIR/$VERSION"/*.def; do
        iconv -f EUC-JP -t UTF-8 "$file" > "$FILES/$(basename "$file")"
    done
    # COPYING is ASCII but for two stray bytes (0xF7 0xF7) on its last
    # line, which are no EUC-JP: kept as ASCII only.
    LC_ALL=C tr -cd '\11\12\40-\176' < "$DIR/$VERSION/COPYING" > "$FILES/COPYING"
fi
exec 9>&-

cmp -s "$FILES/COPYING" "$ROOT/imedict/data/LICENSE-ipadic" \
    || { echo "ipadic: IPAdic's COPYING differs from imedict/data/LICENSE-ipadic: read it, then copy it there" >&2; exit 1; }
cd "$ROOT/tools/mkimewords"
mkdir -p "$(dirname "$OUT")"
# The class count is the file's, never the caller's environment's (a
# tuning run's MKIMEWORDS_CLASSES would make another file); written
# beside OUT and moved, so a stopped run leaves no half file for make.
env -u MKIMEWORDS_CLASSES CARGO_BUILD_JOBS=2 nice -n 19 cargo run --release -q -- "$FILES" "$ROOT/imedict/data/unihan.imedict" "$ROOT/fonts/disk/NotoSansCJK-Regular.ttf" "$OUT.part"
mv "$OUT.part" "$OUT"
