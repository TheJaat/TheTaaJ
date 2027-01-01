#!/bin/sh
# put-enabled.sh DISK NAME... - `start when-asked` services kept on at
# boot on a TaajFS disk (sshd-boot-1): /etc/init/enabled, one name a
# line, as init writes it for `service enable NAME`
# (servicefile/src/enabled.rs). The developer's run disk and
# sshusers64-test's disk get the machine's sshd so; a fresh machine and
# an installed one have no such file, and start it only when an
# administrator says.
#
# Only where the disk has no /etc/init/enabled yet: a run disk kept
# from one run to the next keeps what was decided on it - after
# `service disable sshd` the file is there without sshd, and stays so.
# TFSTOOL names tfstool.
set -u
DISK=$1
shift
TFSTOOL=${TFSTOOL:-tfstool}
if "$TFSTOOL" get "$DISK" etc/init/enabled > /dev/null 2>&1; then
    exit 0
fi
TEXT=$(mktemp) || { echo "put-enabled: no temporary file"; exit 1; }
trap 'rm -f "$TEXT"' EXIT
{
    echo "# Services started at every boot though their file says \`start when-asked\`"
    echo "# (sshd-boot-1): one name a line. Put when the disk was made"
    echo "# (tools/put-enabled.sh); init rewrites it on \`service enable NAME\` and"
    echo "# \`service disable NAME\`, which only an administrator can ask."
    for name in "$@"; do
        echo "$name"
    done
} > "$TEXT"
"$TFSTOOL" mkdir "$DISK" etc > /dev/null 2>&1
"$TFSTOOL" mkdir "$DISK" etc/init > /dev/null 2>&1
"$TFSTOOL" put "$DISK" etc/init/enabled "$TEXT" > /dev/null || { echo "put-enabled: cannot put etc/init/enabled"; exit 1; }
