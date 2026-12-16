#!/bin/sh
# linux-guest.sh - K252's Linux half: TheTaaJ's schedbench.c, built for
# Linux, as a Linux guest's only program, on the same QEMU machine as
# schedbench64-test boots TheTaaJ - KVM where there is one, the same CPU
# model (TAAJ_CPU, e.g. host), 1, 2 and 4 CPUs - so that a wake-up's
# time on TheTaaJ is read beside Linux's on the same host, not beside a
# number from another machine. As J115's smallfiles harness does
# (tools/smallfiles/linux-guest.sh), the kernel is the host's own (on WSL,
# C:\Program Files\WSL\tools\kernel) and the initramfs is written here.
#
#   usage: linux-guest.sh KERNEL WORK LOG [CPUS...]
#     KERNEL  a bzImage
#     WORK    a directory for the programs and the initramfs
#     LOG     the guests' consoles: LOG.1, LOG.2, ...
#     CPUS    the machines' sizes (default 1 2 4, as schedbench-test.sh)
set -eu
KERNEL=$1
WORK=$2
LOG=$3
shift 3
HERE=$(cd "$(dirname "$0")" && pwd)
SCHEDBENCH=$HERE/../../kernel/kernel64/scripts/schedbench.c
mkdir -p "$WORK"
# _GNU_SOURCE: schedbench pins threads with pthread_setaffinity_np, which
# TheTaaJ's libc declares by default and glibc only under it.
gcc -D_GNU_SOURCE -O2 -static -pthread -o "$WORK/schedbench" "$SCHEDBENCH"
gcc -O2 -Wall -static -o "$WORK/init" "$HERE/init.c"
python3 -I "$HERE/../smallfiles/cpio.py" "$WORK/initramfs.cpio" init="$WORK/init" schedbench="$WORK/schedbench"
ACCEL=$([ -r /dev/kvm ] && [ -w /dev/kvm ] && echo kvm || echo tcg)
for cpus in ${*:-1 2 4}; do
    timeout 900 qemu-system-x86_64 -accel "$ACCEL" ${TAAJ_CPU:+-cpu $TAAJ_CPU} -m 1G -smp "$cpus" \
        -display none -no-reboot -kernel "$KERNEL" -initrd "$WORK/initramfs.cpio" \
        -append "console=ttyS0 rdinit=/init quiet panic=-1" -serial "file:$LOG.$cpus" || true
    tr -d '\r' < "$LOG.$cpus" > "$LOG.$cpus.text"
    grep -q "^schedbench: done in" "$LOG.$cpus.text" || { echo "linux-guest: schedbench did not finish on $cpus CPUs (see $LOG.$cpus)"; exit 1; }
    echo "== Linux, $cpus CPUs"
    grep "^schedbench: " "$LOG.$cpus.text"
done
