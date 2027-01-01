#!/bin/sh
# repro-disk-compare.sh ONE TWO - two disk images that should be the same
# bytes (repro-2, make repro-disk-test). Passes quietly with one line; or
# fails with how many bytes are apart, the first offset, its 4 KiB block
# (TaajFS's block, or past a GPT disk's first MiB the partition's), and
# the 32 bytes there on each side - enough to see whether it is a time,
# a volume id, a signature or data in another order.
set -u
ONE=$1
TWO=$2
for disk in "$ONE" "$TWO"; do
    [ -f "$disk" ] || { echo "FAIL: repro-disk: no $disk"; exit 1; }
done
name=$(basename "$ONE")
if cmp -s "$ONE" "$TWO"; then
    echo "repro-disk: $name the same in both places ($(wc -c < "$ONE") bytes, sha256 $(sha256sum < "$ONE" | cut -c1-16)...)"
    exit 0
fi
size1=$(wc -c < "$ONE")
size2=$(wc -c < "$TWO")
[ "$size1" = "$size2" ] || echo "FAIL: repro-disk: $name is $size1 bytes in one place and $size2 in the other"
# cmp -l: offset (from 1, in decimal) and the two bytes (octal), one line each.
apart=$(cmp -l "$ONE" "$TWO" 2>/dev/null | wc -l)
first=$(cmp "$ONE" "$TWO" 2>/dev/null | sed -n 's/.* byte \([0-9]*\),.*/\1/p')
[ -n "$first" ] || { echo "FAIL: repro-disk: $name differs only in its length"; exit 1; }
offset=$((first - 1))
start=$((offset / 16 * 16))
echo "FAIL: repro-disk: $name differs in $apart bytes; the first at offset $offset (0x$(printf '%x' "$offset")), block $((offset / 4096)) byte $((offset % 4096))"
echo "  $ONE:"
od -A x -t x1z -j "$start" -N 32 "$ONE" | head -2 | sed 's/^/    /'
echo "  $TWO:"
od -A x -t x1z -j "$start" -N 32 "$TWO" | head -2 | sed 's/^/    /'
echo "  the first blocks apart: $(cmp -l "$ONE" "$TWO" 2>/dev/null | awk '{ b = int(($1 - 1) / 4096); if (!(b in seen)) { seen[b] = 1; printf "%s%d", (n++ ? " " : ""), b; if (n == 12) exit } }')"
exit 1
