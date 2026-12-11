#!/bin/bash
# kill-hunt.sh - K82's race hunt (k82-hunt-1): kill64-test's disk PCs
# again and again, each round at a fresh random crash point (set d's
# `disk crash N`, kill-test.sh), to find a kill point that loses an
# acknowledged write or leaves a volume unhealthy only sometimes.
#
#   usage: tools/kill-hunt.sh [ROUNDS]          (default 10)
#
#   PARTS="blk nvme"   which disk PCs (default: blk ahci nvme usb)
#   SEEDS="1 2 3"      these seeds, not random ones (a failure again)
#   HUNT_DIR=...       where the summary and the failures' logs go;
#                      default ~/scratch-taaj/kill-hunt (not /tmp: on
#                      these machines /tmp is memory)
#
# Not part of test64: run when asked, at night. Each round runs under
# the machine's test lock (/tmp/taaj-test64.lock, rule 13), at nice 19;
# a round that cannot have the lock within an hour stops the hunt -
# it never boots without it. Each round's disk copies (build/kill64.log.disk.*)
# are deleted after it; a failing round's logs and copies are kept in
# HUNT_DIR/seed-S/ first. HUNT_DIR/summary.txt gets a line a round:
# the seed, the write it crashed at, passed or the first failure.
set -u
ROOT=$(cd "$(dirname "$0")/.." && pwd)
cd "$ROOT" || exit 1
D=${HUNT_DIR:-$HOME/scratch-taaj/kill-hunt}
mkdir -p "$D" || exit 1
ROUNDS=${1:-10}
LOG=build/kill64.log
seeds=${SEEDS:-}
if [ -z "$seeds" ]; then
    for _ in $(seq "$ROUNDS"); do seeds="$seeds $(od -An -N2 -tu2 /dev/urandom | tr -d ' ')"; done
fi
echo "kill-hunt: $(echo $seeds | wc -w) rounds of ${PARTS:-blk ahci nvme usb} at $(git rev-parse --short HEAD), $(date -u +%FT%TZ)" >> "$D/summary.txt"
for seed in $seeds; do
    out=$D/round.log
    # The lock, or no round: -w, so a held lock is waited for, an hour at most.
    if ! flock -w 3600 /tmp/taaj-test64.lock \
        env KILL_SEED="$seed" KILL_PARTS="${PARTS:-blk ahci nvme usb}" nice -n 19 make --no-print-directory kill64-test > "$out" 2>&1; then
        if ! grep -q '^kill-test:' "$out"; then
            # make never reached the test: the lock was not had (or the build failed).
            echo "seed $seed: not run - the test lock was not free within an hour, or the build failed ($(tail -1 "$out"))" >> "$D/summary.txt"
            break
        fi
    fi
    write=$(sed -n 's/^kill-test: set d crashes at write \([0-9]*\) .*/\1/p' "$out")
    if grep -q '^kill64-test passed' "$out"; then
        echo "seed $seed: write ${write:-?}: passed" >> "$D/summary.txt"
    else
        mkdir -p "$D/seed-$seed"
        cp -a "$out" "$LOG".* "$D/seed-$seed/" 2>/dev/null
        echo "seed $seed: write ${write:-?}: FAILED - $(grep -m1 '^FAIL' "$out")" >> "$D/summary.txt"
    fi
    rm -f "$LOG".disk.blk "$LOG".disk.ahci "$LOG".disk.nvme "$LOG".disk.usb "$out"
done
echo "kill-hunt: done; $(grep -c ': FAILED' "$D/summary.txt") failed rounds in all ($D/summary.txt)" >> "$D/summary.txt"
tail -n "$(( $(echo $seeds | wc -w) + 2 ))" "$D/summary.txt"
