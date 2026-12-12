#!/bin/sh
# fat-check.sh - the fat crate (TheTaaJ J68) held to the FAT tools every
# Linux has: mtools, which reads and writes FAT, and fsck.fat, which
# says whether a volume is whole.
#
#   sh tools/fat-check.sh FATTOOL
#
# FATTOOL is the crate's example, built for the host (`make fatcheck`
# does it). For FAT12, FAT16 and FAT32:
#   - volumes made and filled by mkfs.fat and mtools: ours lists the same
#     names and reads the same bytes;
#   - ours changes them (directories, long names, renames, removals,
#     sizes up and down): fsck.fat finds nothing wrong, and mtools lists
#     and reads what ours meant to leave;
#   - ours formats one: fsck.fat finds nothing wrong, and mtools writes
#     to it and ours reads that.
# And a volume in a partition of a disk, as on a USB stick.

set -u
for tool in mkfs.fat fsck.fat mcopy mdir mmd sfdisk; do
    if ! command -v $tool > /dev/null && ! [ -x /usr/sbin/$tool ] && ! [ -x /sbin/$tool ]; then
        echo "fat-check: $tool is not installed (sudo apt install mtools dosfstools fdisk): not checked"
        exit 0
    fi
done
PATH=$PATH:/usr/sbin:/sbin
TOOL=$(cd "$(dirname "$1")" && pwd)/$(basename "$1")
# Names of 255 UTF-16 units: ASCII ones, and 510 bytes of UTF-8 (each é
# one unit) - as long as FAT's names go.
L255=$(printf 'l%.0s' $(seq 255))
M255=$(printf 'm%.0s' $(seq 255))
E255=$(printf 'é%.0s' $(seq 255))
WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT
export MTOOLS_SKIP_CHECK=1 LC_ALL=C.UTF-8
checks=0
cd "$WORK" || exit 1
# Short names' bytes past ASCII in code page 437, as Linux and ours read
# them (mtools' own default is 850).
printf 'default_codepage=437\n' > mtoolsrc
export MTOOLSRC="$WORK/mtoolsrc"

fail() {
    echo "FAIL: $*"
    exit 1
}

# fsck.fat, which must say nothing but its name and the volume's sizes.
whole() { # whole IMAGE WHAT
    report=$(fsck.fat -n "$1" 2>&1)
    status=$?
    [ "$status" = 0 ] && [ "$(echo "$report" | wc -l)" -le 2 ] || fail "$2: fsck.fat says:
$report"
    checks=$((checks + 1))
}

# The names in a volume, as ours and as mtools sees them: a directory's
# with a / after it.
ours() { # ours IMAGE
    "$TOOL" "$1" tree | sed -e 's|^d \(.*\)$|\1/|' -e 's|^f \(.*\) [0-9]*$|\1|' | sort
}
theirs() { # theirs IMAGE
    mdir -i "$1" -/ -b ::/ | sed 's|^::/||' | sort
}

# The same names, and each file the same bytes, read by both.
same() { # same IMAGE WHAT
    ours "$1" > ours.names || fail "$2: ours cannot list it"
    theirs "$1" > theirs.names
    cmp -s ours.names theirs.names || { diff theirs.names ours.names | head; fail "$2: ours lists other names (< mtools, > ours)"; }
    grep -v '/$' ours.names | while IFS= read -r path; do
        "$TOOL" "$1" cat "$path" > ours.data || fail "$2: ours cannot read $path"
        mcopy -n -i "$1" "::/$path" theirs.data
        cmp -s ours.data theirs.data || fail "$2: $path: ours reads other bytes"
    done || exit 1
    checks=$((checks + 1))
}

# Files of the sizes that are edges somewhere: none, one, a sector and
# either side of it, a cluster and more, many clusters.
for size in 0 1 511 512 513 2049 4096 70000; do
    head -c $size /dev/urandom > "data.$size"
done

for kind in 12 16 32; do
    case $kind in
    12) sectors=4000 ;;
    16) sectors=60000 ;;
    32) sectors=600000 ;;
    esac
    image=fat$kind.img

    # 1. Made and filled by mkfs.fat and mtools; read by ours.
    rm -f "$image"
    mkfs.fat -F $kind -C "$image" $((sectors / 2)) > /dev/null || fail "mkfs.fat -F $kind"
    [ "$("$TOOL" "$image" kind)" = $kind ] || fail "FAT$kind: ours takes it for another kind"
    mmd -i "$image" ::/dir "::/dir/Sub Dir" "::/dir/Sub Dir/deeper" ::/many
    mcopy -i "$image" data.0 ::/EMPTY
    mcopy -i "$image" data.1 ::/UPPER.TXT
    mcopy -i "$image" data.511 ::/lower.txt
    mcopy -i "$image" data.512 "::/Mixed Case.Txt"
    mcopy -i "$image" data.513 "::/dir/a very long name with spaces and dots.tar.gz"
    mcopy -i "$image" data.2049 "::/dir/Sub Dir/ünïcødé name.txt"
    mcopy -i "$image" data.4096 "::/dir/Sub Dir/deeper/x"
    mcopy -i "$image" data.70000 ::/big.bin
    # A name of 255 units: 20 long-name entries (J118's names, through
    # protocol v2).
    mcopy -i "$image" data.513 "::/dir/$L255"
    n=0
    while [ $n -lt 150 ]; do
        printf '%s\n' "$n" > one
        mcopy -i "$image" one "::/many/file number $n of many"
        n=$((n + 1))
    done
    same "$image" "FAT$kind made by mtools"

    # 2. Changed by ours: fsck.fat finds it whole, mtools reads it.
    run() { "$TOOL" "$image" "$@" || fail "FAT$kind: fattool $*"; }
    run mkdir "made by us"
    run mkdir "made by us/And A Long Name For A Directory Too"
    run put "made by us/And A Long Name For A Directory Too/file.dat" data.70000
    run put "made by us/SHORT.TXT" data.513
    run put "made by us/short.txt.too" data.1
    run put "made by us/$M255" data.512
    run put "made by us/$E255" data.2049
    run write big.bin 69990 data.512
    run write EMPTY 3000 data.1
    run truncate "dir/Sub Dir/ünïcødé name.txt" 100
    run truncate lower.txt 5000
    run mv UPPER.TXT "made by us/Upper Moved.txt"
    run mv "dir/Sub Dir" "made by us/sub moved"
    run mv "Mixed Case.Txt" "mixed case.txt"
    run rm "made by us/sub moved/deeper/x"
    run rm "made by us/sub moved/deeper"
    n=0
    while [ $n -lt 150 ]; do
        [ $((n % 3)) = 0 ] && run rm "many/file number $n of many"
        n=$((n + 1))
    done
    n=0
    while [ $n -lt 60 ]; do
        printf 'ours %s\n' "$n" > one
        run put "many/another name, ours, number $n" one
        n=$((n + 1))
    done
    whole "$image" "FAT$kind changed by ours"
    same "$image" "FAT$kind changed by ours"
    # What each change should have left, as mtools reads it.
    mcopy -n -i "$image" "::/made by us/$M255" got
    cmp -s got data.512 || fail "FAT$kind: mtools does not read ours' name of 255 units"
    mcopy -n -i "$image" "::/made by us/$E255" got
    cmp -s got data.2049 || fail "FAT$kind: mtools does not read ours' name of 255 units past ASCII"
    mcopy -n -i "$image" ::/big.bin got
    { head -c 69990 data.70000; cat data.512; } > want
    cmp -s got want || fail "FAT$kind: a write over the end"
    mcopy -n -i "$image" ::/EMPTY got
    { head -c 3000 /dev/zero; cat data.1; } > want
    cmp -s got want || fail "FAT$kind: a write past the end of an empty file"
    mcopy -n -i "$image" ::/lower.txt got
    { cat data.511; head -c 4489 /dev/zero; } > want
    cmp -s got want || fail "FAT$kind: a file made longer"
    mcopy -n -i "$image" "::/made by us/sub moved/ünïcødé name.txt" got
    head -c 100 data.2049 > want
    cmp -s got want || fail "FAT$kind: a file made shorter, in a directory moved"
    mdir -i "$image" "::/made by us/sub moved/.." > /dev/null || fail "FAT$kind: a moved directory's .."
    [ "$(mdir -i "$image" -b ::/many | wc -l)" = 160 ] || fail "FAT$kind: 160 names in many"
    checks=$((checks + 4))
    # Names in other letters past ASCII are one name, as Windows has them
    # (fat-case-1): mtools sees one file, not two.
    run mkdir "case"
    run put "case/Ä Umlaut.txt" data.1
    run put "case/ä umlaut.TXT" data.512
    run put "case/Привет" data.1
    run put "case/ПРИВЕТ" data.513
    run mkdir "case/Ωμέγα"
    "$TOOL" "$image" mkdir "case/ΩΜΈΓΑ" 2>/dev/null && fail "FAT$kind: a directory made twice, in other capitals"
    run put "case/straße" data.1
    run put "case/STRASSE" data.1
    run put "case/Kyrillisch.txt" data.511
    run mv "case/Kyrillisch.txt" "case/KYRILLISCH.txt"
    mdir -i "$image" -b ::/case | sed 's|^::/case/||' | sort > got
    printf '%s\n' "KYRILLISCH.txt" "STRASSE" "straße" "Ä Umlaut.txt" "Ωμέγα/" "Привет" | sort > want
    cmp -s got want || { diff want got >&2; fail "FAT$kind: names in other letters not one name"; }
    mcopy -n -i "$image" "::/case/Ä Umlaut.txt" got
    cmp -s got data.512 || fail "FAT$kind: a file written by another case of its name"
    mcopy -n -i "$image" "::/case/KYRILLISCH.txt" got
    cmp -s got data.511 || fail "FAT$kind: a file renamed to its name in capitals"
    # A name mtools made, found by ours in other letters.
    mcopy -i "$image" data.2049 "::/case/Éclair.txt"
    "$TOOL" "$image" cat "case/éCLAIR.TXT" > got || fail "FAT$kind: mtools' name not found in other letters"
    cmp -s got data.2049 || fail "FAT$kind: mtools' file read by another case of its name"
    checks=$((checks + 5))
    # Short names past ASCII in code page 437, as Windows writes them
    # (fat-short-1), mtools reading in 437 too (its own default is 850):
    # in capitals, no "~1" for one with nothing lost, "_" for what 437
    # has not. And mtools' own, made of the same long names, the same.
    printf 'default_codepage=437\n' > mtoolsrc
    run mkdir "short"
    MTOOLSRC=$PWD/mtoolsrc mmd -i "$image" "::/short/theirs"
    for name in "äpfel.txt" "ölgemälde schön.jpeg" "café+x.txt" "Ωmega.bin" "Mixed Case.Txt" "Ψ.txt"; do
        run put "short/$name" data.1
        MTOOLSRC=$PWD/mtoolsrc mcopy -i "$image" data.1 "::/short/theirs/$name"
    done
    MTOOLSRC=$PWD/mtoolsrc mdir -i "$image" ::/short | grep -a ' 1 [0-9]\{4\}-[0-9][0-9]-' | cut -c1-12 | LC_ALL=C sort > got
    printf '%s\n' "ÄPFEL    TXT" "ÖLGEMÄ~1 JPE" "CAFÉ_X~1 TXT" "ΩMEGA    BIN" "MIXEDC~1 TXT" "_~1      TXT" | LC_ALL=C sort > want
    cmp -s got want || { diff want got >&2; fail "FAT$kind: short names past ASCII not in code page 437"; }
    # mtools' own (all but Ψ.txt's: mtools gives a lossy name no "~1",
    # Windows does).
    MTOOLSRC=$PWD/mtoolsrc mdir -i "$image" ::/short/theirs | grep -a ' 1 [0-9]\{4\}-[0-9][0-9]-' | cut -c1-12 | grep -v '^_' | LC_ALL=C sort > theirs
    grep -v '^_' got | grep -v '^ÄPFEL' > ours
    grep -v '^äpfel' theirs > theirs.long
    cmp -s ours theirs.long || { diff ours theirs.long >&2; fail "FAT$kind: short names not mtools' own"; }
    # A short name only (mtools'), read by ours: 437's bytes as Unicode.
    MTOOLSRC=$PWD/mtoolsrc mcopy -i "$image" data.511 "::/short/ÖL.TXT"
    "$TOOL" "$image" cat "short/ÖL.TXT" > got || fail "FAT$kind: a short name past ASCII not found"
    cmp -s got data.511 || fail "FAT$kind: a short name past ASCII not read"
    "$TOOL" "$image" tree | grep -q '^f short/ÖL.TXT ' || fail "FAT$kind: a short name past ASCII not listed as Unicode"
    # mtools' "äpfel.txt", a short name marked small letters: read so.
    "$TOOL" "$image" tree | grep -q '^f short/theirs/äpfel.txt ' || fail "FAT$kind: a short name marked small letters past ASCII not read so"
    checks=$((checks + 5))
    # Everything removed: the space comes back.
    free_before=$("$TOOL" "$image" free)
    run put "spare" data.70000
    run rm "spare"
    [ "$("$TOOL" "$image" free)" = "$free_before" ] || fail "FAT$kind: a removed file's space"
    whole "$image" "FAT$kind after a file removed"

    # 3. Formatted by ours: whole; filled by mtools, read by ours.
    rm -f "$image"
    : > "$image"
    "$TOOL" "$image" format $sectors $kind > /dev/null || fail "fattool format $sectors $kind"
    whole "$image" "FAT$kind formatted by ours"
    mmd -i "$image" "::/a directory"
    mcopy -i "$image" data.70000 "::/a directory/A File.bin"
    mcopy -i "$image" data.1 ::/ONE
    same "$image" "FAT$kind formatted by ours, filled by mtools"
    run put "ours too" data.4096
    whole "$image" "FAT$kind formatted and filled by ours"
    same "$image" "FAT$kind formatted and filled by ours"
done

# 4. The FAT12 root holds 512 names and refuses the next; a volume full
# refuses a file and keeps nothing of it.
rm -f full.img
mkfs.fat -F 12 -C full.img 1000 > /dev/null
n=0
while "$TOOL" full.img put "F$n" data.0 2> /dev/null; do
    n=$((n + 1))
done
[ $n = 512 ] || fail "FAT12's root: $n names, not 512"
rm -f full.img
mkfs.fat -F 12 -C full.img 1000 > /dev/null
head -c 2000000 /dev/zero > huge
"$TOOL" full.img put huge huge 2> /dev/null && fail "a file bigger than the volume was written"
whole full.img "a volume refused a file too big for it"
[ "$(mdir -i full.img -b ::/ | wc -l)" = 0 ] || fail "a file refused was kept"
checks=$((checks + 2))

# 5. In a partition, as on a USB stick: a disk with a partition table,
# the volume from sector 2048.
rm -f disk.img
head -c $((80 * 1024 * 1024)) /dev/zero > disk.img
printf 'label: dos\nstart=2048, type=c\n' | sfdisk -q disk.img || fail "sfdisk"
"$TOOL" "disk.img@2048" format $((80 * 2048 - 2048)) 32 > /dev/null || fail "format in a partition"
"$TOOL" "disk.img@2048" put "in a partition.txt" data.513 || fail "a file in a partition"
mcopy -n -i "disk.img@@1M" "::/in a partition.txt" got || fail "mtools cannot read the partition"
cmp -s got data.513 || fail "in a partition: other bytes"
checks=$((checks + 1))

echo "fat-check: $checks checks, mtools and fsck.fat agree"
