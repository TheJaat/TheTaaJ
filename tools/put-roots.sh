#!/bin/sh
# put-roots.sh DISK ROOTS_DIR - the public web's roots in /etc/tls of a
# TaajFS disk (https-roots-1): each ROOTS_DIR/*.der, as `make roots`
# made them from tls/roots/mozilla.pem. Put again each time, so a disk
# kept from one run to the next has the roots of this build; a root a
# user put there under another name stays. TFSTOOL names tfstool.
set -u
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
