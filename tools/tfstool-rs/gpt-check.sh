#!/bin/sh
# gpt-check.sh - hold TaajFS's GPT (K11, taajfs::partition) to another
# implementation: gdisk's (sgdisk) and util-linux's (sfdisk).
#
#   1. a disk `tfstool gpt` made is one sgdisk finds no problem in, and
#      sgdisk and sfdisk see TaajFS's partition where it is, of its type
#   2. a disk sgdisk partitioned, the volume written into its partition,
#      is found by tfstool
#   3. the same disk with its primary table wiped is found through the
#      copy at the end
#
# Run by `make tfscheck`. A machine without sgdisk or sfdisk skips what
# needs them, and says so.

set -eu

ROOT=$(cd "$(dirname "$0")/../.." && pwd)
TOOL=$ROOT/tools/tfstool-rs/target/release/tfstool
[ -x "$TOOL" ] || { echo "missing $TOOL - run 'make tfscheck'"; exit 1; }
TYPE=63269D6B-DB35-4854-9CD8-787AF848B87B

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
fail() { echo "FAIL: $*"; exit 1; }
ok() { echo "ok    $*"; }

"$TOOL" mkfs "$WORK/volume" 1024 >/dev/null
printf 'on a GPT disk\n' > "$WORK/text"
"$TOOL" put "$WORK/volume" text "$WORK/text" >/dev/null
reads() { [ "$("$TOOL" get "$1" text)" = "on a GPT disk" ]; }

"$TOOL" gpt "$WORK/ours" "$WORK/volume"
reads "$WORK/ours" || fail "tfstool does not read the GPT disk it made"
ok "tfstool reads the GPT disk it made"

if ! command -v sgdisk >/dev/null 2>&1 || ! command -v sfdisk >/dev/null 2>&1; then
    echo "skip  sgdisk or sfdisk not installed (gdisk, util-linux): the GPT is not checked against them"
    exit 0
fi

sgdisk -v "$WORK/ours" | grep -q "No problems found" || fail "sgdisk finds problems in tfstool's GPT: $(sgdisk -v "$WORK/ours" | head -5)"
sgdisk -i 1 "$WORK/ours" | grep -q "Partition GUID code: $TYPE" || fail "sgdisk does not see TaajFS's type"
sgdisk -i 1 "$WORK/ours" | grep -q "First sector: 2048 " || fail "sgdisk does not see the partition at 2048"
sfdisk -d "$WORK/ours" 2>/dev/null | grep -q "start= *2048, size= *8192, type=$TYPE" || fail "sfdisk does not see the partition: $(sfdisk -d "$WORK/ours" 2>&1 | tail -1)"
ok "sgdisk finds no problem in it, and sgdisk and sfdisk see TaajFS's partition"

truncate -s 8M "$WORK/theirs"
sgdisk -n 1:4096:+4M -t 1:$TYPE "$WORK/theirs" >/dev/null
dd if="$WORK/volume" of="$WORK/theirs" bs=512 seek=4096 conv=notrunc status=none
reads "$WORK/theirs" || fail "tfstool does not find the volume in sgdisk's partition"
ok "tfstool finds the volume in a partition sgdisk made"

dd if=/dev/zero of="$WORK/theirs" bs=512 seek=1 count=1 conv=notrunc status=none
reads "$WORK/theirs" || fail "tfstool does not find the volume through the table's copy"
ok "with the primary table wiped, through the copy at the end"
echo "gpt-check passed"
