#!/bin/sh
# netstress-test.sh - many connections at once, through the network
# service's threads (TheTaaJ K203 step 3).
#
#   usage: netstress-test.sh IMAGE DISK LOG SCRIPTS [THREADS [ROUNDS]]
#
# IMAGE and DISK as netbench-test.sh's, on the PC (x86_64); SCRIPTS
# kernel64/scripts, for qemu-boot.sh; NIC as there (virtio-net-pci if not
# given), SMP CPUs (default 4). An echo server on this host
# (tools/netstress-host.py), and typed at the shell:
#
#   netstress 10.0.2.2 PORT THREADS ROUNDS
#
# THREADS threads (default 8) of ROUNDS connections each (default 100),
# half through loopback and half to the echo server through the card,
# every byte checked, one in eight dropped half sent; then nothing left
# over once TIME-WAIT has passed. It runs in the background while
# `route` changes the routing table three times. Then `netinfo`, which
# says the shards.
# Checked: netstress passed; no thread stuck (it ended in time); netinfo
# said the shards; the service did not die.

set -u
IMAGE=$1
DISK=$2
LOG=$3
SCRIPTS=$4
THREADS=${5:-8}
ROUNDS=${6:-100}
HERE=$(dirname "$0")

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

keys() {
    echo "$1" | sed -e 's/ /_/g' -e 's/./& /g' -e 's/-/minus/g' -e 's/_/spc/g' -e 's/\./dot/g' -e 's|/|slash|g'
}

rm -f "$LOG.port" "$LOG"
python3 "$HERE/netstress-host.py" "$LOG.port" &
peer=$!
ticks=0
until [ -s "$LOG.port" ] || [ $ticks -ge 50 ]; do
    sleep 0.1
    ticks=$((ticks + 1))
done
[ -s "$LOG.port" ] || { kill $peer 2>/dev/null; fail "the echo server (netstress-host.py) did not start"; }
read -r port < "$LOG.port"

# In the background, so that the routing table changes while it runs: a
# route added, the router set, the route taken away - each a new table
# the shard's thread takes at its next turn.
KEYS="see:this,machine,is $(keys "netstress 10.0.2.2 $port $THREADS $ROUNDS ") shift-7 ret see:netstress:,$THREADS,threads \
$(keys "route add 10.77.0.0/16 via 10.0.2.2") ret ~ $(keys "route default 10.0.2.2") ret ~ $(keys "route del 10.77.0.0/16") ret ~ \
see~~:netstress:,connections,whole see~~:netstress:,shards see~~:netstress:,p \
$(keys "netinfo") ret next:shards,,"

echo "Booting x86_64 with ${NIC:-virtio-net} and ${SMP:-4} CPUs, for many connections at once (log: $LOG)..."
DISK="$DISK" SMP="${SMP:-4}" KEYS="$KEYS" QEMU_ARGS="-netdev user,id=n0 -device ${NIC:-virtio-net-pci},netdev=n0" \
    "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG" 600
kill -TERM $peer 2>/dev/null
wait $peer

grep -a '^netstress: ' "$LOG"
grep -a '^shards ' "$LOG"
grep -aq '^netstress: FAILED' "$LOG" && fail "netstress failed"
grep -aq '^route: 10\.77\.0\.0/16 by way of 10\.0\.2\.2 on 0, set' "$LOG" &&
    grep -aq '^route: default by way of 10\.0\.2\.2 on 0' "$LOG" &&
    grep -aq '^route: 10\.77\.0\.0/16 taken away' "$LOG" || fail "the three changes of the routing table were not all made"
grep -aq '^netstress: passed' "$LOG" || fail "netstress did not pass (a thread stuck?)"
grep -aEq '^shards   [0-9]+, a thread each; connections [0-9, ]+' "$LOG" || fail "netinfo did not say the shards"
grep -aq '\[process\] [0-9]* "netstress" exited with code 0' "$LOG" || fail "netstress did not exit with 0"
grep -aE '\[process\] [0-9]+ "net" ' "$LOG" && fail "the network service ended"
exit 0
