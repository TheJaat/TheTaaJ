#!/bin/sh
# netbench-parallel-test.sh - several connections at once (TheTaaJ K203):
# whether the network service's one thread is what limits them.
#
#   usage: netbench-parallel-test.sh IMAGE DISK LOG SCRIPTS [MIB [COUNTS]]
#
# IMAGE and DISK as netbench-test.sh's, on the PC (x86_64); SCRIPTS
# kernel64/scripts, for qemu-boot.sh and netbench-host.py; NIC as there
# (virtio-net-pci if not given). MIB each connection's (default 16);
# COUNTS how many at once, in turn (default "1 4 8"). One boot, SMP CPUs
# (default 4), typed at the shell for each count N:
#
#   netbench -p N 10.0.2.2 SINK SOURCE CLOSE MIB
#
# which runs N connections to the host's sink, N from its source and N
# pairs through loopback, each on a thread of its own, and says the
# total, each connection's rate, and the CPU the network service (and
# the busiest others) used meanwhile, in percent of one CPU: the
# service has one thread, so 100% is all it can have. Checked: that
# each was measured, not how fast (a busy host is slower); the numbers
# are printed, for the journal.

set -u
IMAGE=$1
DISK=$2
LOG=$3
SCRIPTS=$4
MIB=${5:-16}
COUNTS=${6:-1 4 8}

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

keys() {
    echo "$1" | sed -e 's/ /_/g' -e 's/./& /g' -e 's/-/minus/g' -e 's/_/spc/g' -e 's/\./dot/g'
}

rm -f "$LOG.ports" "$LOG"
"$SCRIPTS/netbench-host.py" "$LOG.ports" &
peer=$!
ticks=0
until [ -s "$LOG.ports" ] || [ $ticks -ge 50 ]; do
    sleep 0.1
    ticks=$((ticks + 1))
done
[ -s "$LOG.ports" ] || { kill $peer 2>/dev/null; fail "the other side (netbench-host.py) did not start"; }
read -r sink source close < "$LOG.ports"

KEYS="see:this,machine,is"
for n in $COUNTS; do
    KEYS="$KEYS $(keys "netbench -p $n 10.0.2.2 $sink $source $close $MIB") ret \
next~~:netbench:,TCP,out next~~:netbench:,TCP,in next~~:through,loopback next~~:netbench:,done"
done

echo "Booting x86_64 with ${NIC:-virtio-net} and ${SMP:-4} CPUs, for several connections at once (log: $LOG)..."
DISK="$DISK" SMP="${SMP:-4}" KEYS="$KEYS" QEMU_ARGS="-netdev user,id=n0 -device ${NIC:-virtio-net-pci},netdev=n0" \
    "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG" 600
kill -TERM $peer 2>/dev/null
wait $peer

grep -a '^netbench: ' "$LOG"
grep -a '^netbench: .*FAILED' "$LOG" && fail "a measurement failed"
for n in $COUNTS; do
    for what in "TCP out" "TCP in" "TCP through loopback"; do
        grep -aEq "^netbench: $what, $n at once of $MIB MiB: [0-9]+ MB/s in all; each [0-9 ]+ MB/s; net [0-9]+%" "$LOG" ||
            fail "netbench did not measure $what with $n at once"
    done
done
[ "$(grep -ac '\[process\] [0-9]* "netbench" exited with code 0' "$LOG")" -eq "$(echo $COUNTS | wc -w)" ] ||
    fail "a netbench did not exit with 0"
grep -a 'broke' "$LOG" && fail "a connection broke"
exit 0
