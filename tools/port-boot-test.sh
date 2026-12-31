#!/bin/sh
# port-boot-test.sh - a library port's test program in a boot (webkit-1,
# K235's library ports: ports/NAME/NAME-test.c, built by
# tools/build-NAME.sh).
#
#   usage: port-boot-test.sh ARCH IMAGE DISK LOG SCRIPTS PROGRAM SOURCE WITH [FILE...]
#
# ARCH x86_64 or aarch64; IMAGE the kernel's (the ISO, or AArch64's
# image); DISK where the test disk is made; LOG the boot's log; SCRIPTS
# kernel64/scripts (qemu-boot.sh, aarch64-boot.sh, key-names.py);
# PROGRAM the test program, put on the disk under its own name; SOURCE
# its C file; WITH is `files` or `programs`; each FILE is put on the
# disk beside it (its data) - for a directory, what is in it (not the
# directory itself): its files by name, and its directories with
# everything below them, as they are.
#
# TheTaaJ runs `with WITH PROGRAM` in the disk's top directory - the
# files, read and written, and with `programs` the right to start
# programs too, and nothing else - and the program prints
# "PROGRAM: N checks, all passed". N must be at least the check( calls
# written in SOURCE (loops make it more), the program must exit with 0 -
# and so must any copy of itself it starts - and nothing may end by a
# signal or fail in the kernel.

set -u
[ $# -ge 8 ] || { echo "usage: port-boot-test.sh ARCH IMAGE DISK LOG SCRIPTS PROGRAM SOURCE WITH [FILE...]"; exit 2; }
ARCH=$1
IMAGE=$2
DISK=$3
LOG=$4
HERE=$5
PROGRAM=$6
SOURCE=$7
WITH=$8
shift 8
case $WITH in files | programs) ;; *) echo "port-boot-test: WITH is files or programs, not $WITH"; exit 2 ;; esac
ROOT=$(cd "$(dirname "$0")/.." && pwd)
TFSTOOL=${TFSTOOL:-$ROOT/tools/tfstool-rs/target/release/tfstool}
NAME=$(basename "$PROGRAM")

fail() {
    echo "FAIL: $1 (log: $LOG)"
    exit 1
}
keys() { python3 -I "$HERE/key-names.py" "$1" || fail "no keys for: $1"; }

[ -f "$PROGRAM" ] || fail "no $PROGRAM: build it first"
# No earlier run's log can be read as this one's.
rm -f "$DISK" "$LOG"
# The volume: 4096 blocks of 4 KiB (16 MiB), or more when the files need
# it (ICU's data is 27 MB): their blocks, each file's rounded up, a
# quarter again for the volume's own, and 1024 for what the program
# writes. The image is 32 MiB, or the volume's size if larger.
# A directory below costs a block, and its entries their names and 64
# bytes each (more than taajfs's key and node overhead), rounded up per
# directory. (With no FILE, find is never given an empty list: it would
# search the current directory.)
blocks=$( (find "$PROGRAM" "$@" -type f -exec stat -c %s {} +
    if [ $# -gt 0 ]; then
        find "$@" -mindepth 1 -type d -printf '1\n'
        find "$@" -mindepth 1 -printf '%f\t%h\n' | awk -F '\t' '{ n[$2] += length($1) + 64 } END { for (d in n) print n[d] }'
    fi) | awk '{ n += int(($1 + 4095) / 4096) } END { print n + 0 }')
blocks=$(( blocks + blocks / 4 + 1024 ))
[ "$blocks" -gt 4096 ] || blocks=4096
size=$(( blocks * 4096 ))
[ "$size" -gt 33554432 ] || size=33554432
"$TFSTOOL" mkfs "$DISK" "$blocks" > /dev/null && truncate -s "$size" "$DISK" || fail "cannot make the disk"
"$TFSTOOL" put "$DISK" "$NAME" "$PROGRAM" > /dev/null || fail "cannot put $NAME on the disk"
for file in "$@"; do
    if [ -d "$file" ]; then
        # Directories first, each after the one it is in (find's order),
        # then the files. Anything else (a link, a device), or a name
        # with a newline, a tab (the disk's size above splits on tabs) or
        # a backslash, is refused. (One tfstool run per entry: slow for
        # trees of thousands, fine for these.)
        [ -z "$(cd "$file" && find . -mindepth 1 ! -type d ! -type f)" ] || fail "$file holds something not a file or directory"
        tab=$(printf '\t')
        [ "$(cd "$file" && find . -mindepth 1 \( -name '*
*' -o -name "*$tab*" -o -name '*\\*' \) | wc -l)" = 0 ] || fail "$file holds a name with a newline, a tab or a backslash"
        list=$(cd "$file" && find . -mindepth 1 \( -type d -printf 'd %P\n' \) -o \( -type f -printf 'f %P\n' \)) \
            || fail "cannot list $file"
        printf '%s\n' "$list" | while IFS= read -r entry; do
            [ -n "$entry" ] || continue
            path=${entry#? }
            case $entry in
                d*) "$TFSTOOL" mkdir "$DISK" "$path" > /dev/null || fail "cannot make $path on the disk" ;;
            esac
        done || exit 1
        printf '%s\n' "$list" | while IFS= read -r entry; do
            [ -n "$entry" ] || continue
            path=${entry#? }
            case $entry in
                f*) "$TFSTOOL" put "$DISK" "$path" "$file/$path" > /dev/null || fail "cannot put $file/$path on the disk" ;;
            esac
        done || exit 1
    else
        "$TFSTOOL" put "$DISK" "$(basename "$file")" "$file" > /dev/null || fail "cannot put $file on the disk"
    fi
done

# MINUTES (the environment's PORT_TEST_MINUTES, default 10) is how long
# the program may take, and only these waits set it: the boot scripts'
# own limit (120 s below) is for a kernel silent before its idle line.
# The shell's "~~" waits 90 seconds at most; then waits of 90 for the
# program's last line make up the rest, each over at once when the line
# is there.
MINUTES=${PORT_TEST_MINUTES:-10}
case $MINUTES in '' | 0* | *[!0-9]*) echo "port-boot-test: PORT_TEST_MINUTES is a number of minutes, not $MINUTES"; exit 2 ;; esac
wait_end=
waits=$(( (MINUTES * 60 + 89) / 90 ))
while [ "$waits" -gt 1 ]; do
    wait_end="$wait_end see~~:port-test-end,$NAME"
    waits=$((waits - 1))
done
steps="$(keys "echo == $NAME ==") ret ~ $(keys "with $WITH $NAME") ret ~~$wait_end"
steps="$steps $(keys 'echo == end ==') ret ~ $(keys 'echo done') ret ~"

echo "Booting $ARCH for $NAME (log: $LOG)..."
if [ "$ARCH" = aarch64 ]; then
    KEYS="$steps" QEMU_ARGS="-drive file=$DISK,if=none,format=raw,id=d0 -device virtio-blk-device,drive=d0" \
        "$HERE/aarch64-boot.sh" "$IMAGE" "$LOG" 120
else
    DISK="$DISK" SMP=2 KEYS="$steps" "$HERE/qemu-boot.sh" "$IMAGE" "$LOG" 120
fi
[ -f "$LOG" ] || fail "the boot wrote no log"

TEXT=$(tr -d '\r' < "$LOG")
echo "$TEXT" | grep -aq '^== end ==$' || fail "the steps did not all run"
echo "$TEXT" | grep -a "^$NAME: FAILED" | head -20
WRITTEN=$(grep -c 'check(' "$SOURCE")
[ "$WRITTEN" -gt 0 ] || fail "no checks found in $SOURCE"
CHECKS=$(echo "$TEXT" | sed -n "s/^$NAME: \([0-9][0-9]*\) checks, all passed.*/\1/p" | head -1)
[ -n "$CHECKS" ] || fail "$NAME's checks did not all pass"
[ "$CHECKS" -ge "$WRITTEN" ] || fail "only $CHECKS of $NAME's checks ran, of at least $WRITTEN"
echo "$TEXT" | grep -aq "\"$NAME\" exited with code 0" || fail "$NAME did not exit with code 0"
echo "$TEXT" | grep -a "\"$NAME\" exited with code [1-9]" && fail "a $NAME exited with an error"
echo "$TEXT" | grep -a "\"$NAME\" ended by signal" && fail "$NAME was ended by a signal"
echo "$TEXT" | grep -aiE 'panicked at|kernel panic|page fault in kernel|CPU EXCEPTION' && fail "the kernel failed"
echo "$TEXT" | grep -a 'has not answered for' && fail "a service stopped answering during the test"
echo "$NAME ($ARCH): $CHECKS checks passed"
exit 0
