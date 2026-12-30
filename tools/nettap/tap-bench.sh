#!/bin/sh
# tap-bench.sh - netbench over a tap device (K228's step 0): TheTaaJ, or
# a Linux guest in the same QEMU, against netbench-peer on this host.
#
#   usage: tap-bench.sh taaj LOG ISO DISK [MIB]
#          tap-bench.sh linux LOG [MIB]
#
# The tap is made in a network namespace of this user's own (unshare -rn:
# no root, nothing changed on the host's network). In it, the tap
# `taaj0` has 10.0.2.2/24, the address TheTaaJ takes as its router when
# no DHCP answers; the guest is 10.0.2.15. netbench-peer serves netbench's
# three ports on 10.0.2.2.
#
#   - taaj:  TheTaaJ's own netbench, typed at its shell (as netbench-test.sh
#            does), through qemu-boot.sh;
#   - linux: tools/nettap/linux-guest.sh's kernel and initramfs, whose
#            init is netbench-peer's client: the same three TCP
#            measurements and loopback, the same lines.
#
# Environment:
#   VHOST   on or off (default off): the tap's frames moved by the host
#           kernel's vhost-net, or by QEMU's own thread
#   SMP     the guest's CPUs (default 1, as netbench64-test)
#   NIC     the card (default virtio-net-pci)
#   QUEUES  virtio-net queue pairs (default 1)
#   EXCHANGES  also or only (default: neither): short exchanges too, or
#           alone (net-fast-5): a 64-byte request and a 256-byte answer
#           on a new connection each, made by the guest on one thread and
#           on four, and taken by the guest (netbench-peer connecting to
#           it) on one thread and on four
#   PEER    netbench-peer, built (default: built here into LOG's directory)
#   LINUX_DIR  the Linux guest's kernel and initramfs (default
#           ~/src/linux-guest; see linux-guest.sh)
#   TAAJ_ACCEL  kvm or tcg, as qemu-boot.sh (the Makefile sets it)
#
# Prints netbench's lines; fails if a measurement is missing. Run it under
# the boots' lock (flock /tmp/taaj-test64.lock): a measurement shares the
# host with nothing else that boots.

set -u
HERE=$(cd "$(dirname "$0")" && pwd)
WHO=$1
LOG=$2

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}

if [ -z "${TAP_BENCH_NS:-}" ]; then
    case "$WHO" in taaj | linux) ;; *) echo "usage: tap-bench.sh taaj|linux LOG ..." >&2; exit 2 ;; esac
    PEER=${PEER:-$(dirname "$LOG")/netbench-peer}
    if [ ! -x "$PEER" ] || [ "$HERE/netbench-peer.c" -nt "$PEER" ]; then
        gcc -O2 -Wall -static -pthread "$HERE/netbench-peer.c" -o "$PEER" || fail "netbench-peer did not build"
    fi
    export PEER
    TAP_BENCH_NS=1 exec unshare -rn "$0" "$@"
fi

# Several queue pairs (K228 step 4) need a tap with a queue for each:
# multi_queue, which QEMU's queues=N opens N times.
QUEUES=${QUEUES:-1}
if [ "$QUEUES" -gt 1 ]; then
    ip tuntap add dev taaj0 mode tap multi_queue || fail "no multi-queue tap device in the namespace"
else
    ip tuntap add dev taaj0 mode tap || fail "no tap device in the namespace"
fi
ip addr add 10.0.2.2/24 dev taaj0
ip link set taaj0 up
ip link set lo up

VHOST=${VHOST:-off}
NIC=${NIC:-virtio-net-pci}
NETDEV="tap,id=n0,ifname=taaj0,script=no,downscript=no,vhost=$VHOST"
DEVICE="$NIC,netdev=n0"
if [ "$QUEUES" -gt 1 ]; then
    NETDEV="$NETDEV,queues=$QUEUES"
    DEVICE="$DEVICE,mq=on,vectors=$((2 * QUEUES + 2))"
fi

rm -f "$LOG.ports" "$LOG"
"$PEER" serve 10.0.2.2 "$LOG.ports" &
peer=$!
ticks=0
until [ -s "$LOG.ports" ] || [ $ticks -ge 50 ]; do
    sleep 0.1
    ticks=$((ticks + 1))
done
[ -s "$LOG.ports" ] || { kill $peer 2>/dev/null; fail "netbench-peer did not start"; }
read -r sink source close exchange pull < "$LOG.ports"
EXCHANGES=${EXCHANGES:-}

if [ "$WHO" = taaj ]; then
    ISO=$3
    DISK=$4
    MIB=${5:-256}
    keys() {
        echo "$1" | sed -e 's/ /_/g' -e 's/./& /g' -e 's/_/spc/g' -e 's/\./dot/g' -e 's/-/minus/g'
    }
    KEYS="see:this,machine,is"
    if [ "$EXCHANGES" != only ]; then
        KEYS="$KEYS $(keys "netbench 10.0.2.2 $sink $source $close $MIB") ret \
see~~:netbench:,TCP,out see~~:netbench:,TCP,in see~~:netbench:,connections see~~:netbench:,ping see~~:netbench:,done"
    fi
    if [ -n "$EXCHANGES" ]; then
        KEYS="$KEYS $(keys "netbench -e 10.0.2.2 $exchange $pull") ret see~~:netbench:,exchanges,done"
    fi
    KEYS="$KEYS $(keys netinfo) ret see:sent,again"
    echo "Booting TheTaaJ, $NIC on a tap, vhost=$VHOST, $MIB MiB (log: $LOG)..."
    DISK="$DISK" SMP=${SMP:-1} KEYS="$KEYS" QEMU_ARGS="-netdev $NETDEV -device $DEVICE" \
        "$HERE/../../kernel/kernel64/scripts/qemu-boot.sh" "$ISO" "$LOG" 120
else
    MIB=${3:-256}
    LINUX_DIR=${LINUX_DIR:-$HOME/src/linux-guest}
    [ -r "$LINUX_DIR/vmlinuz" ] && [ -r "$LINUX_DIR/initramfs" ] || fail "no Linux guest in $LINUX_DIR (tools/nettap/linux-guest.sh)"
    echo "Booting Linux, $NIC on a tap, vhost=$VHOST, $MIB MiB (log: $LOG)..."
    # As qemu-boot.sh's machine: its accelerator, memory, CPUs, default
    # machine and CPU model; the console on COM1.
    timeout 300 qemu-system-x86_64 -accel "${TAAJ_ACCEL:-tcg}" -m "${MEMORY:-512M}" -smp "${SMP:-1}" \
        -display none -no-reboot -serial "file:$LOG" -monitor none ${TAAJ_CPU:+-cpu $TAAJ_CPU} \
        -kernel "$LINUX_DIR/vmlinuz" -initrd "$LINUX_DIR/initramfs" \
        -append "console=ttyS0 quiet nb=$sink,$source,$close,$([ "$EXCHANGES" = only ] && echo 0 || echo "$MIB")${EXCHANGES:+,$exchange,$pull}" \
        -netdev "$NETDEV" -device "$DEVICE"
fi
kill -TERM $peer 2>/dev/null
wait $peer

grep -a '^netbench: ' "$LOG" | tr -d '\r'
# What was sent again: by the guest (TheTaaJ's netinfo), and by this
# side (the namespace's own counters: segments sent, and sent again).
grep -a '^tcp  .*sent again' "$LOG" | tr -d '\r' | sed 's/^/guest: /'
awk '/^Tcp:/ { if (names) { print "host: tcp " $12 " segments out, " $13 " sent again" } else names = 1 }' /proc/net/snmp
grep -a '^netbench: .*FAILED' "$LOG" && fail "a measurement failed"
if [ "$EXCHANGES" != only ]; then
    grep -aEq "^netbench: TCP out, $MIB MiB: [0-9]+ MB/s" "$LOG" || fail "TCP out was not measured"
    grep -aEq "^netbench: TCP in, $MIB MiB: [0-9]+ MB/s" "$LOG" || fail "TCP in was not measured"
    grep -aEq '^netbench: done' "$LOG" || fail "netbench did not finish"
fi
if [ -n "$EXCHANGES" ]; then
    grep -aEq '^netbench: exchanges done' "$LOG" || fail "the short exchanges did not finish"
fi
exit 0
