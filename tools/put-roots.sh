#!/bin/sh
# put-roots.sh DISK ROOTS_DIR - the public web's roots in /etc/tls of a
# TaajFS disk (https-roots-1): each ROOTS_DIR/*.der, as `make roots`
# made them from tls/roots/mozilla.pem. Put again each time, so a disk
# kept from one run to the next has the roots of this build; a root a
# user put there under another name stays. TFSTOOL names tfstool.
set -u
# Byte order for every sort and glob below (repro-2): the order files go
# on the disk is where each lands, and a locale's collation (en_US sorts
# Etc/GMT+1 and Etc/GMT-1, or a-b and a_b, its own way) would make two
# hosts' disks differ.
export LC_ALL=C
DISK=$1
ROOTS=$2
TFSTOOL=${TFSTOOL:-tfstool}
"$TFSTOOL" mkdir "$DISK" etc > /dev/null 2>&1
"$TFSTOOL" mkdir "$DISK" etc/tls > /dev/null 2>&1
count=0
for root in "$ROOTS"/*.der; do
    [ -f "$root" ] || { echo "put-roots: no roots in $ROOTS"; exit 1; }
    name=$(basename "$root")
    "$TFSTOOL" rm "$DISK" "etc/tls/$name" > /dev/null 2>&1
    "$TFSTOOL" put "$DISK" "etc/tls/$name" "$root" > /dev/null || { echo "put-roots: cannot put etc/tls/$name"; exit 1; }
    count=$((count + 1))
done
echo "put-roots: $count roots in etc/tls"
