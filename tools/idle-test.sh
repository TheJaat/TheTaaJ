#!/bin/sh
# idle-test.sh - runtime power management of an idle device (TheTaaJ
# K83, big-pm-1): the 82574L put in D3hot when no frame went in or out
# for its idle time, and woken by the next frame to send, the traffic
# whole.
#
#   usage: idle-test.sh IMAGE DISK LOG SCRIPTS
#
# IMAGE is an ISO whose boot menu gives the kernel `e1000.idle=3` and
# `e1000.itr=$ITR` (the Makefile's idle-iso64; ITR 4000 if not said, or
# `off`); DISK the test disk; SCRIPTS kernel64/scripts,
# for qemu-boot.sh and tcp-host.py (an echo server on this host). On
# QEMU's own network, typed at the shell:
#
#   ping 10.0.2.2 1                         traffic, the card awake
#   (3 s with nothing: the card in D3hot)
#   tcpsend 10.0.2.2 PORT fill 300000       wakes it; 300000 bytes there
#                                           and back, their sums equal
#   ping 10.0.2.2 6                         a ping a second for 6 s: in
#                                           use, so awake all along
#   (asleep again)
#   ping 10.0.2.2 1                         wakes it again, answered
#
# Checked: the driver's runtime-power line; two sleeps and two wakes, the
# kernel's D0 -> D3 and D3 -> D0 for each; the link up after each wake;
# every ping answered, and the second sleep only after the six (traffic
# is use); the bytes back as sent; no driver restart. K246: the
# interrupts throttled to ITR a second (the driver's line, and QEMU's
# trace of the ITR and EITR writes, again after each wake), or not at all
# for `off`; the trace's count of interrupts sent and held back is said.

set -u
IMAGE=$1
DISK=$2
LOG=$3
SCRIPTS=$4
ITR=${ITR:-4000}

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

keys() {
    echo "$1" | sed -e 's/ /_/g' -e 's/./& /g' -e 's/_/spc/g' -e 's/\./dot/g'
}

said() {
    grep -aEq "$1" "$LOG" || fail "$2"
}

rm -f "$LOG.ports" "$LOG.host" "$LOG"
peer=
trap 'kill -TERM $peer 2>/dev/null' EXIT
"$SCRIPTS/tcp-host.py" "$LOG.ports" "$LOG.host" "$LOG" &
peer=$!
ticks=0
until [ -s "$LOG.ports" ] || [ $ticks -ge 50 ]; do
    sleep 0.1
    ticks=$((ticks + 1))
done
[ -s "$LOG.ports" ] || fail "the echo server (tcp-host.py) did not start"
read -r _ _ ask_port _ < "$LOG.ports"

# Each wait for a sleep names its number: "(sleep N)" is printed once.
KEYS="see~~:e1000.idle=3 $(keys 'ping 10.0.2.2 1') ret ~ see~~:(sleep,1) \
$(keys "tcpsend 10.0.2.2 $ask_port fill 300000") ret ~~ $(keys 'ping 10.0.2.2 6') ret ~~ see~~:(sleep,2) \
$(keys 'ping 10.0.2.2 1') ret ~ $(keys 'echo idle checked') ret ~"

echo "Booting the PC with an 82574L that sleeps when idle (e1000.idle=3; log: $LOG)..."
# QEMU's trace (into $LOG.qemu): what the driver wrote to ITR and EITR,
# and each MSI-X message sent or held back by the throttling.
TRACE="-trace e1000e_irq_itr_set -trace e1000e_irq_eitr_set -trace e1000e_irq_msix_notify_vec -trace e1000e_irq_postponed_by_xitr"
DISK="$DISK" SMP=1 KEYS="$KEYS" QEMU_ARGS="-netdev user,id=n0 -device e1000e,netdev=n0 $TRACE" \
    "$SCRIPTS/qemu-boot.sh" "$IMAGE" "$LOG" 60
kill -TERM $peer 2>/dev/null
wait $peer 2>/dev/null

said '\[e1000\] Intel 82574L at .*: address ..:..:..:..:..:.., link up' "the card's driver did not start"
said '\[e1000\] runtime power \(e1000\.idle=3\): D3hot after 3 s without a frame in or out' "the driver did not take e1000.idle=3"
said '\[e1000\] idle for 3 s: the card quiet, in D3hot \(sleep 1\)$' "the idle card was not put in D3hot"
said '\[e1000\] idle for 3 s: the card quiet, in D3hot \(sleep 2\)$' "the card was not put in D3hot a second time"
said '\[e1000\] woken by a frame to send.*: D3hot -> D0, set up again, link up in [0-9]+ ms \(wake 1\)$' "the card was not woken by the frames to send"
said '\[e1000\] woken by a frame to send.*: D3hot -> D0, set up again, link up in [0-9]+ ms \(wake 2\)$' "the card was not woken a second time"
[ "$(grep -ac '\[pci\] .*: D0 -> D3, for its driver$' "$LOG")" -ge 2 ] || fail "the kernel did not say D0 -> D3 twice"
[ "$(grep -ac '\[pci\] .*: D3 -> D0, for its driver$' "$LOG")" -ge 2 ] || fail "the kernel did not say D3 -> D0 twice"
[ "$(grep -ac '^56 bytes from 10\.0\.2\.2: seq=1 ' "$LOG")" -eq 3 ] || fail "the three pings' first were not all answered"
said '^6 sent to 10\.0\.2\.2, 6 answered' "the six pings after the first wake were not all answered"
six=$(grep -an '^56 bytes from 10\.0\.2\.2: seq=6 ' "$LOG" | head -1 | cut -d: -f1)
second=$(grep -anF '(sleep 2)' "$LOG" | head -1 | cut -d: -f1)
[ -n "$six" ] && [ -n "$second" ] && [ "$second" -gt "$six" ] || fail "the card slept while it was in use (a ping a second, its idle time 3 s)"
said '^tcpsend: 300000 bytes sent, sum ([0-9a-f]{8})' "tcpsend did not send 300000 bytes after the wake"
sent=$(grep -ao 'tcpsend: 300000 bytes sent, sum [0-9a-f]*' "$LOG" | sed 's/.* sum //')
said "^tcpsend: 300000 bytes back, sum $sent" "the 300000 bytes did not come back as they were sent"
[ "$(grep -ac '\[e1000\] .* at .*: address ' "$LOG")" -eq 1 ] || fail "the driver was started again (it should have woken the card, not ended)"
grep -aq 'the card would not wake' "$LOG" && fail "the card would not wake"
said '^idle checked' "the shell did not run to the end"
# K246: the throttling, as the driver says and as QEMU saw it written -
# at the start and after each of the two wakes (a reset clears it).
if [ "$ITR" = off ]; then
    said '\[e1000\] interrupts not throttled \(e1000\.itr=off\)' "the driver did not say its interrupts are not throttled"
else
    interval=$((1000000000 / (ITR * 256)))
    said "\[e1000\] interrupts throttled: at most $ITR a second \(ITR and each vector's EITR $interval\)" "the driver did not throttle its interrupts to $ITR a second"
    [ "$(grep -ac "e1000e_irq_itr_set.*[^0-9]$interval\$" "$LOG.qemu")" -ge 3 ] || fail "QEMU did not see ITR set to $interval three times (the start and two wakes)"
    [ "$(grep -ac "e1000e_irq_eitr_set.*[^0-9]$interval\$" "$LOG.qemu")" -ge 15 ] || fail "QEMU did not see the five EITRs set to $interval three times"
fi
echo "idle-test: interrupts sent $(grep -ac e1000e_irq_msix_notify_vec "$LOG.qemu"), held back by the throttling $(grep -ac e1000e_irq_postponed_by_xitr "$LOG.qemu") (QEMU's trace, e1000.itr=$ITR)"
# What the kernel wrote again (QEMU resets the 82574L out of D3hot).
grep -a 'MSI-X entries written again after D3hot' "$LOG" | head -2
grep -a '\[e1000\] woken by\|\[e1000\] idle for' "$LOG"
echo "idle-test: passed"
exit 0
