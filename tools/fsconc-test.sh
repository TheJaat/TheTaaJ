#!/bin/sh
# fsconc-test.sh ISO FSCONC OUT: the file service with 1, 2 and 4
# clients at once (J78's baseline, design-j78-k203-1). A measurement,
# not among test64's parts: it checks that every measurement was made,
# never how fast.
#
# Boots the PC with a disk holding fsconc, as fsbench-test.sh does, and
# types `with files fsconc 1 2 4` twice: the first run warms the block
# cache and the service, the second is the one to read. CPUS (default
# "4 4 1") is the boots, one for each count of CPUs: two with 4 CPUs,
# so a number can be told from the host's noise, and one with 1 for
# what several CPUs change. Run it with TAAJ_ACCEL=kvm and
# TAAJ_CPU=host for numbers worth comparing (the Makefile's way of
# working out TAAJ_ACCEL is not here: this script is not in it).
#
# The numbers: OUT/summary.
set -u
ISO=$1
FSCONC=$2
OUT=$3
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
SCRIPTS=$ROOT/kernel/kernel64/scripts
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
CPUS=${CPUS:-4 4 1}

fail() {
    echo "FAIL: $1"
    exit 1
}
keys() { python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"; }

mkdir -p "$OUT"
RUN="$(keys 'with files fsconc 1 2 4') ret ~~"
KEYS="$RUN $RUN $(keys 'echo == end ==') ret ~"

n=0
for cpus in $CPUS; do
    n=$((n + 1))
    disk=$OUT/disk.$n
    rm -f "$disk"
    "$TFSTOOL" mkfs "$disk" 8192 > /dev/null && truncate -s 32M "$disk" && "$TFSTOOL" mkdir "$disk" bin > /dev/null \
        && "$TFSTOOL" put "$disk" bin/fsconc "$FSCONC" > /dev/null || fail "cannot make $disk"
    echo "boot $n: $cpus CPUs (${TAAJ_ACCEL:-tcg}, CPU ${TAAJ_CPU:-QEMU's})..."
    DISK=$disk SMP=$cpus MEMORY=${MEMORY:-1G} KEYS="$KEYS" "$SCRIPTS/qemu-boot.sh" "$ISO" "$OUT/boot.$n.log" 400 > /dev/null 2>&1
    tr -d '\r' < "$OUT/boot.$n.log" > "$OUT/boot.$n.text"
    grep -aEq '(^|> )== end ==$' "$OUT/boot.$n.text" || fail "boot $n: the steps did not all run"
    grep -aEq 'fsconc: FAILED|fsconc: this program|usage: fsconc|KERNEL PANIC|CPU EXCEPTION|THE SYSTEM HAS STOPPED' "$OUT/boot.$n.text" \
        && fail "boot $n: $(grep -aE 'fsconc: FAILED|fsconc: this|usage: fsconc|PANIC|EXCEPTION|STOPPED' "$OUT/boot.$n.text" | head -1)"
    [ "$(grep -ac 'fsconc: done in' "$OUT/boot.$n.text")" -eq 2 ] || fail "boot $n: fsconc did not finish twice"
    rm -f "$disk"
done

{
    echo "Second runs only. Each line: the requests a second from all threads together; one request's mean, 99th percentile and longest time as a client saw it."
    n=0
    for cpus in $CPUS; do
        n=$((n + 1))
        echo
        echo "Boot $n, $cpus CPUs:"
        # The second run's lines: those after the first "done in".
        awk '/fsconc: done in/ { runs++; next } runs == 1 && /fsconc: [0-9]+ at once/ { sub(/.*fsconc: /, "  "); print }' "$OUT/boot.$n.text"
    done
} > "$OUT/summary"
cat "$OUT/summary"
echo "fsconc: 1, 2 and 4 clients at once measured on every boot"
