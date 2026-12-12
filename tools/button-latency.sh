#!/bin/sh
# button-latency.sh ISO DISK OUT N (gpe-1) - QEMU's power button (system_powerdown) to
# power's "pressed" line, to the guest's S5 write, and to QEMU's exit;
# N boots, milliseconds, a line each. Every wait bounded (a first run,
# 2026-12-10, waited for ever after nc found no monitor socket). The
# logs go next to OUT. Run under the test lock, at night:
#   flock /tmp/taaj-test64.lock tools/button-latency.sh build/image64.iso DISK build/latency.txt 5
ISO=$1; DISK=$2; OUT=$3; N=$4
HERE=$(cd "$(dirname "$0")/../kernel/kernel64/scripts" && pwd)
WORK=$(dirname "$OUT")
: > "$OUT"
upto() { # SECONDS PATTERN FILE: 0 when seen
    n=$(( $1 * 100 ))
    while [ $n -gt 0 ]; do grep -aq "$2" "$3" 2>/dev/null && return 0; sleep 0.01; n=$((n - 1)); done
    return 1
}
i=0
while [ $i -lt "$N" ]; do
    i=$((i + 1))
    LOG=$WORK/latency$i.log
    cp "$DISK" "$LOG.disk"
    DISK="$LOG.disk" KEYS="see~~:power,button:,armed" "$HERE/qemu-boot.sh" "$ISO" "$LOG" 90 > /dev/null 2>&1 &
    boot=$!
    upto 60 "power button: armed" "$LOG" || { echo "boot $i: never armed" >> "$OUT"; wait $boot; continue; }
    upto 5 "" "$LOG.monitor" ; [ -S "$LOG.monitor" ] || { echo "boot $i: no monitor socket" >> "$OUT"; wait $boot; continue; }
    sleep 3 # settled
    t0=$(date +%s%N)
    echo system_powerdown | nc -U -N "$LOG.monitor" > /dev/null
    upto 10 "\[power\] the power button was pressed" "$LOG"; t1=$(date +%s%N)
    upto 30 "ACPI S5" "$LOG"; t2=$(date +%s%N)
    wait $boot; t3=$(date +%s%N)
    echo "boot $i: pressed seen $(( (t1 - t0) / 1000000 )) ms, S5 written $(( (t2 - t0) / 1000000 )) ms, QEMU gone $(( (t3 - t0) / 1000000 )) ms" >> "$OUT"
done
