#!/bin/sh
# put-hosts.sh DISK - /etc/hosts on a TaajFS disk (hosts-1), from
# tools/hosts.default: localhost's lines. Only where the disk has none
# yet: a run disk kept from one run to the next keeps what was written
# in it. TFSTOOL names tfstool.
set -u
DISK=$1
HERE=$(dirname "$0")
TFSTOOL=${TFSTOOL:-tfstool}
if "$TFSTOOL" get "$DISK" etc/hosts > /dev/null 2>&1; then
    exit 0
fi
"$TFSTOOL" mkdir "$DISK" etc > /dev/null 2>&1
"$TFSTOOL" put "$DISK" etc/hosts "$HERE/hosts.default" > /dev/null || { echo "put-hosts: cannot put etc/hosts"; exit 1; }
