#!/bin/sh
# linux-guest.sh - the Linux guest that K228's measurement runs beside
# TheTaaJ (tools/nettap/tap-bench.sh linux): Alpine's "virt" kernel, and
# an initramfs of our own whose init is netbench-peer.
#
#   usage: linux-guest.sh [DIR]   (default ~/src/linux-guest)
#
# Fetched once into DIR/dl (about 43 MB): Alpine 3.23's netboot kernel
# (vmlinuz-virt, Linux 6.18) and its modules (modloop-virt, squashfs).
# From the modules only virtio-net and the two it needs are taken
# (unsquashfs). Made: DIR/vmlinuz and DIR/initramfs (about 1.3 MB: the
# static netbench-peer and three modules). No root, no Alpine userland.

set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
DIR=${1:-$HOME/src/linux-guest}
URL=https://dl-cdn.alpinelinux.org/alpine/v3.23/releases/x86_64/netboot
KVER=6.18.60-0-virt

mkdir -p "$DIR/dl"
for f in vmlinuz-virt modloop-virt; do
    [ -s "$DIR/dl/$f" ] || curl -sSf -o "$DIR/dl/$f" "$URL/$f"
done
M=modules/$KVER/kernel
if [ ! -s "$DIR/mods/$M/drivers/net/virtio_net.ko" ]; then
    unsquashfs -q -f -d "$DIR/mods" "$DIR/dl/modloop-virt" \
        "$M/net/core/failover.ko" "$M/drivers/net/net_failover.ko" "$M/drivers/net/virtio_net.ko"
fi
gcc -O2 -Wall -static -pthread "$HERE/netbench-peer.c" -o "$DIR/init"
python3 -I "$HERE/make-initramfs.py" "$DIR/initramfs" "$DIR/init" \
    "$DIR/mods/$M/net/core/failover.ko" "$DIR/mods/$M/drivers/net/net_failover.ko" \
    "$DIR/mods/$M/drivers/net/virtio_net.ko"
cp "$DIR/dl/vmlinuz-virt" "$DIR/vmlinuz"
echo "linux-guest: $DIR/vmlinuz and $DIR/initramfs"
