#!/bin/sh
# exfat-check.sh - the fat crate's exFAT reader (TheTaaJ J119) held to
# exfatprogs, the exFAT tools Linux has.
#
#   sh tools/exfat-check.sh FATTOOL SAMPLES
#
# FATTOOL is the crate's example, built for the host; SAMPLES a
# directory where the crate's tests wrote the volumes they made
# (EXFAT_SAMPLES; `make fatcheck` does both). Two checks:
#   - the tests' own volumes, made by a builder that shares no code with
#     the reader, are whole to fsck.exfat: so what the reader is tested
#     against is exFAT, not only what the reader thinks it is;
#   - volumes mkfs.exfat makes - sectors of 512 bytes to 4 KiB, clusters
#     of 512 bytes to 1 MiB, a volume of 2 GiB (its bitmap in several
#     clusters) - mount: the reader finds their label, the free clusters
#     dump.exfat finds, and an empty root.

set -u
for tool in mkfs.exfat fsck.exfat dump.exfat; do
    if ! command -v $tool > /dev/null && ! [ -x /usr/sbin/$tool ] && ! [ -x /sbin/$tool ]; then
        echo "exfat-check: $tool is not installed (sudo apt install exfatprogs): not checked"
        exit 0
    fi
done
PATH=$PATH:/usr/sbin:/sbin
TOOL=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
SAMPLES=$2
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
checks=0

fail() {
    echo "FAIL: $*"
    exit 1
}

count=0
for image in "$SAMPLES"/*.img; do
    [ -e "$image" ] || fail "no volumes in $SAMPLES: run the crate's tests with EXFAT_SAMPLES=$SAMPLES"
    fsck.exfat -n "$image" > "$WORK/fsck" 2>&1 || fail "fsck.exfat finds $image damaged: $(tail -3 "$WORK/fsck")"
    "$TOOL" "$image" exfat tree > /dev/null || fail "the reader cannot walk $image"
    count=$((count + 1))
done
checks=$((checks + count))

for shape in "64M 512 4K" "64M 512 512" "64M 4K 4K" "64M 4K 64K" "64M 1024 1M" "2G 512 4K"; do
    set -- $shape
    image=$WORK/mkfs.img
    rm -f "$image"
    truncate -s "$1" "$image"
    mkfs.exfat -q -s "$2" -c "$3" -L "Stick $2" "$image" > /dev/null 2>&1 || fail "mkfs.exfat $shape"
    label=$("$TOOL" "$image" exfat label) || fail "the reader cannot mount mkfs.exfat's $shape"
    [ "$label" = "Stick $2" ] || fail "$shape: the label is '$label'"
    free=$("$TOOL" "$image" exfat free)
    want=$(dump.exfat "$image" 2>/dev/null | sed -n 's/^Free Clusters: *//p')
    [ "$free" = "$want" ] || fail "$shape: $free clusters free, dump.exfat says $want"
    [ -z "$("$TOOL" "$image" exfat tree)" ] || fail "$shape: the root is not empty"
    checks=$((checks + 3))
done
echo "exfat-check: $checks checks, fsck.exfat and dump.exfat agree ($count volumes of the tests', 6 of mkfs.exfat's)"
