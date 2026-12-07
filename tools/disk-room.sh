#!/bin/sh
# disk-room.sh DISK MIN - stops a test at once, and says why, when the
# test disk it has just made has fewer than MIN blocks (4 KiB) free.
#
# Its tests write to the disk while they run (files, logs, crash
# reports, swap). A disk made too full failed in the middle of a test,
# as something else: on 2026-12-05 the boot test's clib wrote its files
# with 34 blocks left, and every one FAILED; std64-test's "put: no free
# blocks"; on 2026-12-06 ab64-test and install64-test could not put the
# loader. Each cost a night test run. Checked where the disk is made, it
# is found in the first second, with the disk and the numbers.
#
#   TFSTOOL   tfstool-rs (the Makefile's TFSTOOL_RS)
set -u
DISK=$1
MIN=$2
TFSTOOL=${TFSTOOL:-tools/tfstool-rs/target/release/tfstool}
free=$("$TFSTOOL" ls "$DISK" 2>/dev/null | grep -Eo '[0-9]+ blocks free' | grep -Eo '^[0-9]+')
if [ -z "$free" ]; then
    echo "FAIL: disk-room: could not read how much of $DISK is free"
    exit 1
fi
if [ "$free" -lt "$MIN" ]; then
    size=$(( $(stat -c %s "$DISK") / 4096 ))
    echo "FAIL: disk-room: $DISK has $free blocks free of $size ($((free * 4)) KiB) after its files;"
    echo "      its tests need $MIN at least (TEST_DISK_MIN_FREE). Make the disk bigger:"
    echo "      TEST_DISK_BLOCKS, BOOT_TEST_DISK_BLOCKS or BOOT_PUT_DISK_BLOCKS, or the size the rule gives."
    exit 1
fi
