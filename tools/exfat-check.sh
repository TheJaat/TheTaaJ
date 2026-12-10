#!/bin/sh
# exfat-check.sh - the fat crate's exFAT reader (TheTaaJ J119) held to
# exfatprogs, the exFAT tools Linux has.
#
#   sh tools/exfat-check.sh FATTOOL SAMPLES
#
# FATTOOL is the crate's example, built for the host; SAMPLES a
# directory where the crate's tests wrote the volumes they made
# (EXFAT_SAMPLES; `make fatcheck` does both). Four checks:
#   - the tests' own volumes, made by a builder that shares no code with
#     the reader, are whole to fsck.exfat: so what the reader is tested
#     against is exFAT, not only what the reader thinks it is;
#   - volumes mkfs.exfat makes - sectors of 512 bytes to 4 KiB, clusters
#     of 512 bytes to 1 MiB, a volume of 2 GiB (its bitmap in several
#     clusters) - mount: the reader finds their label, the free clusters
#     dump.exfat finds, and an empty root;
#   - the volumes the writer made (J119's third step: written-*.img,
#     after hundreds of random changes) are clean to fsck.exfat, hold
#     what the tests' model says (written-*.tree, as the reader lists
#     them), and have the free clusters dump.exfat counts - which must be
#     the model's (written-*.free: every cluster not held by a file or
#     the system's);
#   - the volumes of a run of changes cut off after each of its writes
#     (crash/cut-*.img) are clean to fsck.exfat, or hold only what a cut
#     can leave: clusters marked used past a file's end ("more clusters
#     are allocated") and, from a move cut in two, two names for one
#     file ("already allocated for the other file"); and, from a set
#     longer than a sector cut between its two writes, secondary entries
#     with no file entry ("unknown entry type 0xc0" or "0xc1"), which the
#     reader passes over; and fsck.exfat -y
#     makes them clean. (That every finished file reads back is the
#     test's own check.)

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
    case "$image" in */written-*) continue ;; esac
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
written=0
for image in "$SAMPLES"/written-*.img; do
    [ -e "$image" ] || fail "no written volumes in $SAMPLES"
    base=${image%.img}
    fsck.exfat -n "$image" > "$WORK/fsck" 2>&1 || fail "fsck.exfat finds the written $image damaged: $(tail -3 "$WORK/fsck")"
    "$TOOL" "$image" exfat tree | sort > "$WORK/tree" || fail "the reader cannot walk $image"
    sort "$base.tree" | cmp -s - "$WORK/tree" || fail "$image does not hold what the model says: $(sort "$base.tree" | diff - "$WORK/tree" | head -5)"
    free=$(dump.exfat "$image" 2>/dev/null | sed -n 's/^Free Clusters: *//p')
    [ "$free" = "$(cat "$base.free")" ] || fail "$image: dump.exfat counts $free clusters free, the model $(cat "$base.free")"
    [ "$free" = "$("$TOOL" "$image" exfat free)" ] || fail "$image: the reader's free clusters are not dump.exfat's"
    written=$((written + 1))
done
checks=$((checks + 4 * written))

cuts=0
damaged=0
for image in "$SAMPLES"/crash/*.img; do
    [ -e "$image" ] || fail "no cut-off volumes in $SAMPLES/crash"
    "$TOOL" "$image" exfat tree > /dev/null || fail "the reader cannot walk the cut-off $image"
    if ! fsck.exfat -n "$image" > "$WORK/fsck" 2>&1; then
        other=$(grep 'ERROR' "$WORK/fsck" | grep -v 'more clusters are allocated' | grep -v 'cluster is already allocated for the other file' | grep -v 'unknown entry type 0xc[01] ')
        [ -z "$other" ] || fail "cut off, $image has more than clusters past an end or a move in two: $other"
        cp "$image" "$WORK/fix.img"
        fsck.exfat -y "$WORK/fix.img" > /dev/null 2>&1
        fsck.exfat -n "$WORK/fix.img" > "$WORK/fsck" 2>&1 || fail "fsck.exfat -y does not mend $image: $(tail -3 "$WORK/fsck")"
        damaged=$((damaged + 1))
    fi
    cuts=$((cuts + 1))
done
checks=$((checks + 2 * cuts))
echo "exfat-check: $checks checks, fsck.exfat and dump.exfat agree ($count volumes of the tests', 6 of mkfs.exfat's, $written written; $cuts cut off, $damaged of them mended by fsck.exfat -y)"
