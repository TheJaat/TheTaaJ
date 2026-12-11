#!/bin/sh
# ext4-check.sh - the ext4 crate (TheTaaJ J119) held to Linux's own
# ext4 tools: a tree of files is made here and put on volumes by
# mkfs.ext4 -d (no root needed), with the features on and off; e2fsck
# -D indexes their big directories, and finds them clean. Then each is
# read back by the crate's ext4tool and compared with the tree: every
# path, kind, size, link target, and every file's bytes.
#
#   sh tools/ext4-check.sh EXT4TOOL
#
# EXT4TOOL is the crate's example, built for the host (`make ext4check`
# does both). Without e2fsprogs it says so, and checks nothing.

set -u
for tool in mkfs.ext4 e2fsck tune2fs; do
    if ! command -v $tool > /dev/null && ! [ -x /usr/sbin/$tool ] && ! [ -x /sbin/$tool ]; then
        echo "ext4-check: $tool is not installed (sudo apt install e2fsprogs): not checked"
        exit 0
    fi
done
PATH=$PATH:/usr/sbin:/sbin
TOOL=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
WORK=$(mktemp -d "${TMPDIR:-/tmp}/ext4-check.XXXXXX")
trap 'rm -rf "$WORK"' EXIT

fail() {
    echo "FAIL: $*"
    exit 1
}

# The tree: files small and big, empty and sparse, names past ASCII and
# with spaces, deep, 3000 names in one directory, links fast and slow.
SRC=$WORK/tree
mkdir -p "$SRC/deep/a/b/c/d/e/f/g/h/i/j/k/l" "$SRC/many" "$SRC/with space"
printf 'hello from the host\n' > "$SRC/small.txt"
: > "$SRC/empty"
head -c 900000 /dev/urandom > "$SRC/big.bin"
printf 'sparse' | dd of="$SRC/sparse" bs=1 seek=1500000 2>/dev/null
truncate -s 3000000 "$SRC/sparse"
printf 'unicode\n' > "$SRC/dé jà vu"
printf 'deep\n' > "$SRC/deep/a/b/c/d/e/f/g/h/i/j/k/l/bottom"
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
while [ $i -lt 3000 ]; do
    printf '%s\n' $i > "$SRC/many/name $i of the many"
    i=$((i + 1))
done
ln -s small.txt "$SRC/fast link"
ln -s "a/very/long/target/that/needs/a/block/of/its/own/a/very/long/target/that/needs/a/block/of/its/own/end" "$SRC/slow link"

# The tree as ext4tool prints a volume's: "d PATH", "f PATH SIZE",
# "l PATH TARGET", sorted.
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
for shape in "ext4|-b 4096" "csum-off|-b 1024 -O ^metadata_csum,^64bit,uninit_bg" "inline|-b 1024 -O inline_data -I 512" \
    "meta_bg|-b 1024 -O meta_bg,^resize_inode" "tea|-b 2048 hash_alg=tea" "ext3|-t ext3 -b 1024" "ext2|-t ext2 -b 4096 -I 128"; do
    name=${shape%%|*}
    args=${shape#*|}
    hash=
    case "$args" in *hash_alg=*) hash=${args##*hash_alg=}; args=${args%% hash_alg=*} ;; esac
    image=$WORK/$name.img
    # shellcheck disable=SC2086
    mkfs.ext4 -q -F -N 4000 $args -d "$SRC" "$image" 32M > "$WORK/mkfs" 2>&1 || fail "$name: mkfs.ext4 $args: $(tail -2 "$WORK/mkfs")"
    [ -z "$hash" ] || tune2fs -E hash_alg=$hash "$image" > /dev/null 2>&1 || fail "$name: tune2fs hash_alg=$hash"
    e2fsck -f -y -D "$image" > /dev/null 2>&1
    [ $? -le 1 ] || fail "$name: e2fsck -D"
    e2fsck -f -n "$image" > "$WORK/fsck" 2>&1 || fail "$name: e2fsck finds it damaged: $(tail -3 "$WORK/fsck")"
    "$TOOL" "$image" tree | grep -v '^d lost+found$' | LC_ALL=C sort > "$WORK/got" || fail "$name: ext4tool cannot walk it"
    if [ "$name" = inline ]; then
        # mke2fs 1.47.2 with inline_data writes a sparse file short (to
        # just past its last data): the tree is the same but for its size.
        sed -i 's|^f sparse [0-9]*$|f sparse short|' "$WORK/got"
        sed 's|^f sparse [0-9]*$|f sparse short|' "$WORK/want" > "$WORK/want.inline"
        cmp -s "$WORK/want.inline" "$WORK/got" || fail "$name: the tree is not the one made: $(diff "$WORK/want.inline" "$WORK/got" | head -5)"
    else
        cmp -s "$WORK/want" "$WORK/got" || fail "$name: the tree is not the one made: $(diff "$WORK/want" "$WORK/got" | head -5)"
    fi
    checks=$((checks + $(wc -l < "$WORK/want")))
    for path in small.txt empty big.bin sparse "dé jà vu" "deep/a/b/c/d/e/f/g/h/i/j/k/l/bottom" "with space/a file" "$L255" "$EURO" "$D200/$L255" "many/name 2999 of the many"; do
        [ "$name" = inline ] && [ "$path" = sparse ] && continue
        "$TOOL" "$image" cat "$path" | cmp -s - "$SRC/$path" || fail "$name: $path is not what was put there"
        checks=$((checks + 1))
    done
    label=$("$TOOL" "$image" stat small.txt) || fail "$name: ext4tool stat"
    [ "${label%% *}" = "$(stat -c %a "$SRC/small.txt")" ] || fail "$name: small.txt's mode is $label"
    checks=$((checks + 1))
    rm -f "$image"
done
echo "ext4-check: $checks checks, mkfs.ext4's volumes read back as the tree they were made from (7 kinds: ext4, no checksums or 64bit, inline_data, meta_bg, TEA's hash, ext3, ext2)"
