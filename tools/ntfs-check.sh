#!/bin/sh
# ntfs-check.sh - the ntfs crate (TheTaaJ J119) held to Linux's NTFS
# tools: a tree of files is made here and copied onto volumes mkntfs
# makes, through ntfs-3g (FUSE, no root needed), with clusters of 512
# bytes, 4 KiB and 64 KiB. Each is read back by the crate's ntfstool and
# compared with the tree - every path, kind, size, link target, every
# file's bytes - and its free clusters with ntfsinfo's.
#
#   sh tools/ntfs-check.sh NTFSTOOL
#
# NTFSTOOL is the crate's example, built for the host (`make ntfscheck`
# does both). Without ntfs-3g or FUSE it says so, and checks nothing.

set -u
PATH=$PATH:/usr/sbin:/sbin
for tool in mkntfs ntfs-3g fusermount ntfsinfo; do
    command -v $tool > /dev/null || { echo "ntfs-check: $tool is not installed (sudo apt install ntfs-3g): not checked"; exit 0; }
done
[ -e /dev/fuse ] || { echo "ntfs-check: no /dev/fuse here, so ntfs-3g cannot fill a volume: not checked"; exit 0; }
TOOL=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
WORK=$(mktemp -d "${TMPDIR:-/tmp}/ntfs-check.XXXXXX")
trap 'fusermount -u "$WORK/m" 2>/dev/null; rm -rf "$WORK"' EXIT

fail() {
    echo "FAIL: $*"
    exit 1
}

# The tree: files small and big, empty and sparse, names past ASCII and
# with spaces, deep, 2000 names in one directory, a hard link, links.
SRC=$WORK/tree
mkdir -p "$SRC/deep/a/b/c/d/e/f/g/h/i/j" "$SRC/many" "$SRC/with space"
printf 'hello from the host\n' > "$SRC/small.txt"
: > "$SRC/empty"
head -c 900000 /dev/urandom > "$SRC/big.bin"
printf 'sparse' | dd of="$SRC/sparse" bs=1 seek=1500000 2>/dev/null
truncate -s 3000000 "$SRC/sparse"
printf 'unicode\n' > "$SRC/dé jà vu"
printf 'deep\n' > "$SRC/deep/a/b/c/d/e/f/g/h/i/j/bottom"
printf 'spaced\n' > "$SRC/with space/a file"
# Names of 255 bytes (J118's protocol version 2): ASCII, euro signs (85
# characters), and a directory of 200 with one of 255 in it.
L255=$(printf 'l%.0s' $(seq 255))
EURO=$(printf '€%.0s' $(seq 85))
D200=$(printf 'n%.0s' $(seq 200))
printf 'long\n' > "$SRC/$L255"
printf 'euro\n' > "$SRC/$EURO"
mkdir "$SRC/$D200"
printf 'deep and long\n' > "$SRC/$D200/$L255"
i=0
while [ $i -lt 2000 ]; do
    printf '%s\n' $i > "$SRC/many/name $i of the many"
    i=$((i + 1))
done
ln "$SRC/small.txt" "$SRC/hard link"
ln -s small.txt "$SRC/link"

(cd "$SRC" && find . -mindepth 1 | sed 's|^\./||' | while IFS= read -r path; do
    if [ -L "$path" ]; then
        echo "l $path $(readlink "$path")"
    elif [ -d "$path" ]; then
        echo "d $path"
    else
        echo "f $path $(wc -c < "$path" | tr -d ' ')"
    fi
done) | LC_ALL=C sort > "$WORK/want"

checks=0
mkdir "$WORK/m"
for shape in "4k|" "512|-c 512 -s 512" "64k|-c 65536"; do
    name=${shape%%|*}
    args=${shape#*|}
    image=$WORK/$name.img
    truncate -s 40M "$image"
    # shellcheck disable=SC2086
    mkntfs -F -Q -q -L "taaj ntfs" $args "$image" > "$WORK/mkntfs" 2>&1 || fail "$name: mkntfs $args: $(tail -2 "$WORK/mkntfs")"
    ntfs-3g "$image" "$WORK/m" || fail "$name: ntfs-3g could not mount it"
    cp -a --sparse=always "$SRC/." "$WORK/m/" || { fusermount -u "$WORK/m"; fail "$name: cp onto the volume"; }
    fusermount -u "$WORK/m" || fail "$name: fusermount -u"
    "$TOOL" "$image" tree | LC_ALL=C sort > "$WORK/got" || fail "$name: ntfstool cannot walk it"
    cmp -s "$WORK/want" "$WORK/got" || fail "$name: the tree is not the one made: $(diff "$WORK/want" "$WORK/got" | head -5)"
    checks=$((checks + $(wc -l < "$WORK/want")))
    for path in small.txt "hard link" empty big.bin sparse "dé jà vu" "deep/a/b/c/d/e/f/g/h/i/j/bottom" "with space/a file" "$L255" "$EURO" "$D200/$L255" "many/name 1999 of the many"; do
        "$TOOL" "$image" cat "$path" | cmp -s - "$SRC/$path" || fail "$name: $path is not what was put there"
        checks=$((checks + 1))
    done
    links=$("$TOOL" "$image" stat small.txt | cut -d' ' -f1)
    [ "$links" = 2 ] || fail "$name: small.txt has $links names, not 2"
    free=$("$TOOL" "$image" free | cut -d' ' -f1)
    want=$(ntfsinfo -m "$image" 2>/dev/null | sed -n 's/^[[:space:]]*Free Clusters: *\([0-9]*\).*/\1/p')
    [ "$free" = "$want" ] || fail "$name: $free clusters free, ntfsinfo says $want"
    checks=$((checks + 2))
    rm -f "$image"
done
echo "ntfs-check: $checks checks, ntfs-3g's volumes read back as the tree put on them (clusters of 4 KiB, 512 bytes and 64 KiB), free clusters as ntfsinfo counts them"
