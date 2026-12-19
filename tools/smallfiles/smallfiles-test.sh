#!/bin/sh
# smallfiles-test.sh - J115: small files on TheTaaJ, measured beside
# Linux's ext4 on the same QEMU machine and disk (journal entry 492,
# smallfiles-1).
#
#   usage: smallfiles-test.sh ISO A64_IMAGE WORK FSBENCH A64_FSBENCH [LINUX_KERNEL MODULES_DIR]
#
# 1. TheTaaJ, x86-64 (KVM where there is one), one CPU, 512 MiB, a disk of
#    256 MiB (TaajFS, 65536 blocks) as virtio-blk-pci with cache=unsafe:
#    `with files fsbench small SIZE COUNT` for 0, 100 and 4096 bytes,
#    1000 and 10000 files.
# 2. TheTaaJ, AArch64 (emulated, TCG): the same for 1000 files only. Its
#    times are an emulated CPU's, and not to be compared with Linux's.
# 3. With LINUX_KERNEL (a bzImage) and its MODULES_DIR: linux-guest.sh,
#    the same steps on ext4 in a Linux guest on the same machine and disk.
# 4. On the host: fileserver's `smallfiles` example, TaajFS's own code
#    with no disk and no messages.
#
# QUICK=1: only the PC, only 1000 files - for trying a change.
# SIZES="...": the file sizes, in bytes (default 0 100 4096) - e.g. a
# file of 32 KiB, past a message, to time READ_INTO and WRITE_FROM
# (fs-copy-1).
# TIMES=1: `etc/fs-times` on the disks, so the file service says where
# each kind of request's time goes (smallfiles-2); the lines in the summary.
# NODEFER=1: `etc/fs-no-defer` on the disks, so a file made by OPEN is
# answered only after its commit (as before block-arena-1 made the other
# way, smallfiles-3's, the default).
#
# Checks that every run finished and nothing failed - never how fast.
# The table goes to WORK/summary, printed at the end.
set -u
ISO=$1
A64_IMAGE=$2
WORK=$3
FSBENCH=$4
A64_FSBENCH=$5
LINUX_KERNEL=${6:-}
MODULES=${7:-}
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/../.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
mkdir -p "$WORK"
# The disks are 256 MiB each: gone when the script ends, however it ends.
trap 'rm -f "$WORK/disk.x86_64" "$WORK/disk.aarch64" "$WORK/linux/ext4.img"' EXIT

fail() {
    echo "FAIL: $1"
    exit 1
}
keys() { python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"; }
disk() { # disk FILE PROGRAM: 65536 blocks of 4 KiB, the program in /bin
    rm -f "$1"
    "$TFSTOOL" mkfs "$1" 65536 > /dev/null && truncate -s 256M "$1" && "$TFSTOOL" mkdir "$1" bin > /dev/null \
        && "$TFSTOOL" put "$1" bin/fsbench "$2" > /dev/null || fail "cannot make $1"
    if [ -n "${NODEFER:-}" ]; then
        printf 'on\n' > "$1.defer"
        "$TFSTOOL" mkdir "$1" etc > /dev/null 2>&1
        "$TFSTOOL" put "$1" etc/fs-no-defer "$1.defer" > /dev/null || fail "cannot put etc/fs-no-defer on $1"
        rm -f "$1.defer"
    fi
    if [ -n "${TIMES:-}" ]; then
        printf 'on\n' > "$1.times"
        "$TFSTOOL" mkdir "$1" etc > /dev/null 2>&1
        "$TFSTOOL" put "$1" etc/fs-times "$1.times" > /dev/null || fail "cannot put etc/fs-times on $1"
        rm -f "$1.times"
    fi
}
runs() { # runs COUNT...: the keys for every size at those counts
    for count in "$@"; do
        for size in $SIZES; do
            printf '%s ret ~~ ~~ ~~ ~~ ~~ ' "$(keys "with files fsbench small $size $count")"
        done
    done
    printf '%s ret ~' "$(keys 'echo == end ==')"
}
# After the PC's runs (j115-9): the disk filled, so that fs's block cache
# holds all it may, then a program that takes memory until it runs low
# (memuser hold) - fs must give its cache back at once (memd waits only
# 50 ms before it ends a program). PRESSURE= leaves it out.
PRESSURE=${PRESSURE-1}
pressure_after() { # pressure_after KEYS: KEYS with the pressure step before their last line
    printf '%s' "${1%"$(keys 'echo == end ==')"*}"
    pressure
    printf '%s ret ~' "$(keys 'echo == end ==')"
}
pressure() {
    [ -n "$PRESSURE" ] || return 0
    printf '%s ret ~~ ' "$(keys 'with files fsbench fill')"
    printf '%s ret see~~:block,cache,gives,back ~ ' "$(keys 'memuser hold &')"
}

echo "J115: small files on TheTaaJ (x86-64, then AArch64 emulated), on Linux's ext4, and on the host (logs: $WORK)..."
disk "$WORK/disk.x86_64" "$FSBENCH"
# memuser for the pressure step: built beside fsbench (a disk program).
if [ -n "$PRESSURE" ]; then
    MEMUSER=$(dirname "$FSBENCH")/memuser
    [ -f "$MEMUSER" ] || fail "no $MEMUSER for the pressure step (PRESSURE= leaves it out)"
    "$TFSTOOL" put "$WORK/disk.x86_64" bin/memuser "$MEMUSER" > /dev/null || fail "cannot put memuser on the disk"
fi
QUICK=${QUICK:-}
SIZES=${SIZES:-0 100 4096}
# COUNTS: the PC's file counts instead (j115-9: a few hundred files, all
# of them in fs's cache, against a thousand that are not).
X86_COUNTS=${COUNTS:-$([ -n "$QUICK" ] && echo 1000 || echo "1000 10000")}
ARCHES=$([ -n "$QUICK" ] && echo x86_64 || echo "x86_64 aarch64")
# shellcheck disable=SC2086 # the counts are words
DISK="$WORK/disk.x86_64" SMP=1 MEMORY=512M KEYS="$(pressure_after "$(runs $X86_COUNTS)")" "$SCRIPTS/qemu-boot.sh" "$ISO" "$WORK/x86_64.log" 1800 > /dev/null 2>&1
if [ -z "$QUICK" ]; then
    disk "$WORK/disk.aarch64" "$A64_FSBENCH"
    SLOTS=1 KEYS="$(runs 1000)" QEMU_ARGS="-smp 1 -drive file=$WORK/disk.aarch64,if=none,format=raw,cache=unsafe,id=d0 -device virtio-blk-device,drive=d0" \
        "$SCRIPTS/aarch64-boot.sh" "$A64_IMAGE" "$WORK/aarch64.log" 3600 > /dev/null 2>&1
fi
for arch in $ARCHES; do
    log=$WORK/$arch.log
    [ -f "$log" ] || fail "no log $log"
    tr -d '\r' < "$log" > "$log.text"
    grep -aq '^== end ==$' "$log.text" || fail "$log: the runs did not all finish"
    grep -aEq 'fsbench: FAILED|fsbench: usage|KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "$log.text" \
        && fail "$log: $(grep -aE 'fsbench: FAILED|fsbench: usage|PANIC|EXCEPTION|STOPPED' "$log.text" | head -1)"
done
counts_of() { [ "$1" = x86_64 ] && echo "$X86_COUNTS" || echo 1000; }
if [ -n "$PRESSURE" ]; then
    given=$(grep -a '\[fs\] memory runs low: the block cache gives back' "$WORK/x86_64.log.text" | head -1 | sed -n 's/.*gives back \([0-9]*\) of its \([0-9]*\) KiB.*/\1 \2/p')
    [ -n "$given" ] || fail "x86_64: fs did not give its block cache back when memory ran low"
    set -- $given
    [ "$1" -ge 8192 ] || fail "x86_64: fs gave back only $1 of its $2 KiB when memory ran low"
    grep -aq 'fsbench: filled:' "$WORK/x86_64.log.text" || fail "x86_64: the disk was not filled before the pressure step"
    echo "x86_64: memory short, fs gave back $1 of its $2 KiB of block cache"
fi
for arch in $ARCHES; do
    for count in $(counts_of $arch); do
        for size in $SIZES; do
            grep -aEq "fsbench: small $size B x $count: made [0-9.]+ us, looked up [0-9.]+ us, read [0-9.]+ us, removed [0-9.]+ us each; made by name [0-9.]+ us each" "$WORK/$arch.log.text" \
                || fail "$arch: no \"fsbench: small $size B x $count\""
        done
    done
done

LINUX=
if [ -n "$LINUX_KERNEL" ] && [ -f "$LINUX_KERNEL" ]; then
    "$HERE/linux-guest.sh" "$LINUX_KERNEL" "$MODULES" "$WORK/linux" "$WORK/linux.log" > /dev/null || fail "the Linux guest: see $WORK/linux.log"
    LINUX=$WORK/linux.log.text
fi
(cd "$ROOT/fileserver" && cargo run --release --quiet --example smallfiles) > "$WORK/host.log" 2>&1 || fail "fileserver's smallfiles example: $(tail -3 "$WORK/host.log")"

SUMMARY=$WORK/summary
{
    echo "| System | Files | Size | Made | Looked up | Read | Removed (us each) |"
    echo "|---|---|---|---|---|---|---|"
} > "$SUMMARY"
row() { # row LABEL FILE COUNT SIZE PATTERN-PREFIX
    line=$(grep -a "$5" "$2" | head -1)
    [ -n "$line" ] || return 0
    made=$(echo "$line" | sed -n 's/.*made \([0-9.]*\) us.*/\1/p')
    looked=$(echo "$line" | sed -n 's/.*looked up \([0-9.]*\) us.*/\1/p')
    read=$(echo "$line" | sed -n 's/.*read \([0-9.]*\) us.*/\1/p')
    removed=$(echo "$line" | sed -n 's/.*removed \([0-9.]*\) us.*/\1/p')
    echo "| $1 | $3 | $4 | $made | $looked | $read | $removed |" >> "$SUMMARY"
}
# shellcheck disable=SC2086 # the counts are words
for count in $(echo $X86_COUNTS 1000 10000 | tr ' ' '\n' | sort -nu); do
    for size in $SIZES; do
        row "TheTaaJ, TaajFS (PC, ${TAAJ_ACCEL:-tcg})" "$WORK/x86_64.log.text" $count $size "fsbench: small $size B x $count: made"
        [ -n "$LINUX" ] && row "Linux, ext4, fsync each" "$LINUX" $count $size "smallfiles: small $size B x $count (sync)"
        [ -n "$LINUX" ] && row "Linux, ext4, no fsync" "$LINUX" $count $size "smallfiles: small $size B x $count (nosync)"
        row "TaajFS's code alone (host)" "$WORK/host.log" $count $size "smallfiles: small $size B x $count "
        [ $count = 1000 ] && [ -f "$WORK/aarch64.log.text" ] && row "TheTaaJ, TaajFS (AArch64, emulated)" "$WORK/aarch64.log.text" $count $size "fsbench: small $size B x $count: made"
    done
done
{
    echo
    echo "Made by name (Files::write: TRUNCATE, then WRITE), us each:"
    grep -a "made by name" "$WORK/x86_64.log.text" | sed 's/.*fsbench: small \([0-9]*\) B x \([0-9]*\):.*made by name \([0-9.]*\) us.*/- \1 B x \2: \3/'
    echo
    echo "A request's floor on TheTaaJ (STAT of dev/null; STAT on an open file), us each:"
    grep -a "a request's floor" "$WORK/x86_64.log.text" | sed "s/.*fsbench: small \([0-9]*\) B x \([0-9]*\): a request's floor - STAT of dev\/null \([0-9.a-z]*\) us, STAT on an open file \([0-9.]*\) us.*/- \1 B x \2: \3; \4/"
    echo
    echo "A read's parts on TheTaaJ (j115-10), each timed alone over the same files, us each:"
    grep -a "a read's parts" "$WORK/x86_64.log.text" | sed "s/.*fsbench: small \([0-9]*\) B x \([0-9]*\): a read's parts - /- \1 B x \2: /"
    if [ -n "${TIMES:-}" ]; then
        echo
        echo "The file service's steps (TIMES=1), each line the last 1000 requests of a kind:"
        grep -a "\[fs\] times" "$WORK/x86_64.log.text" | sed 's/^.*\[fs\] /- /'
    fi
    echo
    echo "TaajFS's code inside TheTaaJ (fsbench, a volume in its own memory), after each run:"
    grep -a "fsbench: TaajFS's code here" "$WORK/x86_64.log.text" | sed 's/.*fsbench: /- /'
    echo
    echo "TaajFS's code alone, on the host, with what reaches the disk:"
    cat "$WORK/host.log"
} >> "$SUMMARY"
cat "$SUMMARY"
echo "J115: every run finished"
