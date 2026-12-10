#!/bin/sh
# fs-suspend-test.sh ISO DISK LOG - the file service holds a suspend
# until its data is safe (fs-suspend-1; suspend-3's S3, K158).
#
# One boot, one CPU, ACPI S3 offered (as suspend-3's suspend-test.sh:
# `-global PIIX4_PM.disable_s3=0`; QEMU's `system_wakeup` wakes it):
#   - a file written at the shell just before `suspend`;
#   - asleep, then woken;
#   - the file read back after the wake.
# The log must show: fs holding suspends at its start; fs ready - what it
# held committed and the disk flushed - before the kernel started the
# sleep, and how long that took; power waiting for its holders and all
# of them ready; fs told of the wake, with nothing to redo.
# Every wait is bounded (qemu-boot.sh's steps).
set -u
ISO=$1
DISK=$2
LOG=$3
HERE=$(cd "$(dirname "$0")" && pwd)
SCRIPTS=$(cd "$HERE/../../kernel/kernel64/scripts" && pwd)

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}
text() { tr -d '\r\f' < "$LOG"; }
has() { text | grep -aEq "$1" || fail "$2"; }
keys() { python3 -I "$SCRIPTS/key-names.py" "$1" || fail "no keys for: $1"; }
# The line number of the first line matching $1 (0 if none).
at() { text | grep -anE "$1" | head -1 | cut -d: -f1; }

[ -f "$DISK" ] || fail "no test disk at $DISK"
S3="-global PIIX4_PM.disable_s3=0 -global ICH9-LPC.disable_s3=0"
echo "Booting, writing a file, suspending and waking (log: $LOG)..."
STEPS="see~~:this,machine,is $(keys 'echo written-before-sleep > kept.txt') ret ~"
STEPS="$STEPS $(keys 'suspend') ret asleep !system_wakeup see~~:suspend:,slept"
STEPS="$STEPS $(keys 'cat kept.txt') ret ~ $(keys 'poweroff') ret ~~"
DISK=$DISK SMP=1 KEYS="$STEPS" QEMU_ARGS="$S3" "$SCRIPTS/qemu-boot.sh" "$ISO" "$LOG" 240 > /dev/null 2> "$LOG.err"

has '^\[fs\] holds suspends: ' "fs did not hold suspends at its start"
has '^\[acpi\] suspend: to S3 ' "the machine did not start the sleep"
has '^\[fs\] suspend coming: what was held committed and the disk flushed in [0-9]+\.[0-9]{3} ms; ready$' "fs was not ready before the suspend"
ready=$(at '^\[fs\] suspend coming: ')
slept=$(at '^\[acpi\] suspend: to S3 ')
[ "$ready" -lt "$slept" ] || fail "fs said it was ready (line $ready) after the sleep began (line $slept)"
has '^\[power\] suspend: ([0-9]+) of \1 holders ready$' "power did not have every holder ready (fs among them)"
has '^\[fs\] woke: nothing to redo' "fs was not told of the wake"
has 'suspend: slept [0-9]+ s, and back$' "the shell's suspend got no answer"
woke=$(at 'suspend: slept [0-9]+ s, and back$')
kept=$(text | grep -anE '^written-before-sleep$' | tail -1 | cut -d: -f1)
[ -n "$kept" ] && [ "$kept" -gt "$woke" ] || fail "the file written before the sleep was not read back after it"
took=$(text | sed -n 's/^\[fs\] suspend coming: .* flushed in \([0-9.]*\) ms; ready$/\1/p' | head -1)
holders=$(text | sed -n 's/^\[power\] suspend: \([0-9]*\) of \1 holders ready$/\1/p' | head -1)
echo "the file service held the suspend: ready in $took ms, before the sleep ($holders of $holders holders ready); the file written before it read back after the wake"
